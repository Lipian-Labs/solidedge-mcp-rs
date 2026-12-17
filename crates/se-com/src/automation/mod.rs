// SPDX-License-Identifier: MIT OR Apache-2.0
//! Drives a running automation server, Solid Edge in the first place, late-bound through
//! `IDispatch`, from one dedicated single-threaded-apartment (STA) thread.
//!
//! # Threading
//!
//! A [`Session`] owns one worker thread. The worker enters an STA, attaches, owns every COM object
//! and makes every COM call; nothing COM-related (interfaces, `VARIANT`s, `BSTR`s) leaves it.
//! [`Session`] is `Send + Sync` and cheap to clone; its methods queue a request and wait for the
//! reply with a timeout, trading only in plain values: [`Value`], [`Handle`], [`Status`] and
//! [`AutomationError`]. While idle the worker pumps window messages, as an STA must (see
//! `worker.rs` for the wait it uses and why). Dropping the last clone stops the worker, which
//! releases every object and leaves the apartment.
//!
//! # Attach, never launch
//!
//! [`ActiveObject`] attaches with `GetActiveObject` to the object a running server registered for
//! its ProgID ([`SOLID_EDGE_PROG_ID`] by default) and never starts one: a server that is not
//! running is [`AutomationError::NotRunning`]. The attach step sits behind the [`Connector`] trait
//! so tests can hand the worker another root object. When a call reports that the server is gone
//! (the `HRESULT`s listed under errors), every handle is dropped, the session is marked
//! disconnected, the call fails with [`AutomationError::Disconnected`], and only
//! [`Session::attach`] or the next request on [`Target::Root`] attaches again, under a new epoch.
//! [`Session::status`] never attaches, and a request on a handle from before the disconnect is
//! [`AutomationError::StaleHandle`] without attaching: callers get their child handles again.
//!
//! # Calls
//!
//! [`Session::get`], [`Session::call`] and [`Session::put`] address the root ([`Target::Root`]) or
//! an object handle by member name. The name is checked first (1 to 128 ASCII letters, digits and
//! `_`, not starting with a digit), at most [`MAX_ARGUMENTS`] positional arguments are passed (in
//! the reversed order `DISPPARAMS` wants), then `GetIDsOfNames` and `Invoke` run with
//! `DISPATCH_PROPERTYGET`, `DISPATCH_METHOD` or `DISPATCH_PROPERTYPUT` (with the named argument
//! `DISPID_PROPERTYPUT`). Named arguments are not offered. A put whose value is an object is
//! refused ([`AutomationError::ObjectPutRefused`]): it would need `DISPATCH_PROPERTYPUTREF`, which
//! is left out until a tool needs it. The locale is `LOCALE_USER_DEFAULT`.
//!
//! # Values
//!
//! See [`Value`] for the `VARTYPE` table. Strings are capped at [`MAX_STRING_UNITS`] UTF-16 units,
//! the strings of one request or result at [`MAX_TOTAL_STRING_UNITS`], array elements at
//! [`MAX_ARRAY_ELEMENTS`] per request or result. `VT_DATE` stays the OLE `f64`
//! ([`OleDate::to_civil`] converts it); `VT_CY` and `VT_DECIMAL` are kept exactly
//! ([`Currency`], [`Decimal`]) rather than rounded to `f64` or refused, because properties of
//! those types exist and an exact value costs nothing. Deliberately unsupported until phase 4, as
//! [`AutomationError::UnsupportedType`]: `VT_BYREF` (by-reference outputs), arrays of more than
//! one dimension or of arrays, `VT_RECORD`, `VT_UNKNOWN` without `IDispatch`, and every other
//! `VARTYPE` not in the table.
//!
//! # Handles
//!
//! Every object a call returns goes into the session's handle table (at most
//! [`SessionOptions::max_handles`], [`DEFAULT_MAX_HANDLES`] by default) and comes back as a
//! [`Handle`]: session, connection epoch, slot and generation, so a handle that was released,
//! predates a reconnect or belongs to another session is [`AutomationError::StaleHandle`] and
//! never another object. The same object returned twice gets two handles. [`Session::release`]
//! and [`Session::release_all`] give objects back; a disconnect and the shutdown release all.
//!
//! # Timeouts and busy
//!
//! Every request uses the session's timeout ([`SessionOptions::call_timeout`], or
//! [`Session::with_timeout`]). A request still queued when its caller gives up never runs. A COM
//! call cannot be abandoned, so a call that timed out while running leaves the worker busy: new
//! requests fail at once with [`AutomationError::Busy`] (member and running time) instead of
//! queueing behind it, until it returns; its result is then dropped on the worker, its objects
//! released, never added to the handle table. A worker that is merely occupied queues up to
//! [`SessionOptions::queue_capacity`] requests ([`AutomationError::QueueFull`] beyond), each
//! waiting with its own timeout.
//!
//! # Errors
//!
//! | `HRESULT` | [`AutomationError`] |
//! |---|---|
//! | `MK_E_UNAVAILABLE` from `GetActiveObject` | `NotRunning` |
//! | `CO_E_CLASSSTRING`, `REGDB_E_CLASSNOTREG` from `CLSIDFromProgID` | `UnknownProgId` |
//! | any other attach failure | `AttachFailed` |
//! | `DISP_E_UNKNOWNNAME`, `DISP_E_MEMBERNOTFOUND` | `MemberNotFound` |
//! | `DISP_E_BADPARAMCOUNT`, `DISP_E_PARAMNOTOPTIONAL` | `BadArgumentCount` |
//! | `DISP_E_TYPEMISMATCH` (with `puArgErr`), `DISP_E_OVERFLOW`, `DISP_E_BADVARTYPE` | `TypeMismatch` |
//! | `DISP_E_PARAMNOTFOUND` (with `puArgErr`) | `ParameterNotFound` |
//! | `DISP_E_EXCEPTION` | `Exception` (source, description, `wCode`, `scode`, after the deferred fill-in) |
//! | `RPC_E_DISCONNECTED`, `CO_E_OBJNOTCONNECTED`, `RPC_E_SERVER_DIED`, `RPC_E_SERVER_DIED_DNE`, `RPC_E_CONNECTION_TERMINATED`, `CO_E_SERVER_STOPPING`, `RPC_S_SERVER_UNAVAILABLE`, `RPC_S_CALL_FAILED`, `RPC_S_CALL_FAILED_DNE`, `RPC_E_INVALID_OBJECT` (also as an exception's `scode`) | `Disconnected` |
//! | anything else | `Com` |
//!
//! The backend's own refusals are `InvalidName`, `TooManyArguments`, `ObjectPutRefused`,
//! `UnsupportedType`, `OutOfRange`, `TooLarge`, `StaleHandle`, `HandleTableFull`, `Timeout`,
//! `Busy`, `QueueFull`, `WorkerStart` and `WorkerGone`.
//!
//! This module exists on Windows only.

mod error;
mod handles;
mod value;

// COM calls need `unsafe`; these modules opt in, each block with a `// SAFETY:` note.
#[allow(unsafe_code)]
mod connect;
#[allow(unsafe_code)]
mod filter;
#[allow(unsafe_code)]
mod invoke;
#[allow(unsafe_code)]
mod variant;
#[allow(unsafe_code)]
mod window;
#[allow(unsafe_code)]
mod worker;

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;

pub use connect::{ActiveObject, Connector, MAX_PROG_ID_LEN, SOLID_EDGE_PROG_ID};
pub use error::{Access, AutomationError, StartCause};
pub use filter::{MAX_REPLY_MARGIN, RETRY_MAX_DELAY, RETRY_MIN_DELAY};
pub use handles::DEFAULT_MAX_HANDLES;
pub use invoke::{MAX_ARGUMENTS, MAX_INFO_UNITS, MAX_NAME_LEN};
pub use value::{
    CivilDateTime, Currency, Decimal, Handle, HandleParseError, MISSING_SCODE, OleDate, Value,
};
pub use variant::{MAX_ARRAY_ELEMENTS, MAX_STRING_UNITS, MAX_TOTAL_STRING_UNITS};
pub use window::{DialogState, MAX_CLASS_UNITS, MAX_TITLE_UNITS, WhyUnknown};
pub use worker::{
    DEFAULT_CALL_TIMEOUT, DEFAULT_QUEUE_CAPACITY, DEFAULT_SHUTDOWN_TIMEOUT, MAX_QUEUE_CAPACITY,
    Session, SessionOptions, Status, Target,
};
