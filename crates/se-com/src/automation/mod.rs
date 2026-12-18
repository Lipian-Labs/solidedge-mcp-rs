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
//! # Attach, never launch Solid Edge
//!
//! [`ActiveObject`] attaches with `GetActiveObject` to the object a running server registered for
//! its ProgID ([`SOLID_EDGE_PROG_ID`] by default) and never starts one: a server that is not
//! running is [`AutomationError::NotRunning`]. The attach step sits behind the [`Connector`] trait
//! so tests can hand the worker another root object. Solid Edge is only ever attached to. The
//! one connector that may start a server is [`CreatedObject`] (`CoCreateInstance` with
//! `CLSCTX_LOCAL_SERVER`), kept for helper servers that run hidden and end by themselves once
//! released, Design Manager ([`DESIGN_MANAGER_PROG_ID`]) in the first place; a failure there is
//! [`AutomationError::CreateFailed`] with its `HRESULT`. When a call on the root reports that the
//! server is gone (the `HRESULT`s listed under errors), every handle is dropped, the session is
//! marked disconnected, the call fails with [`AutomationError::Disconnected`], and only
//! [`Session::attach`] or the next request on [`Target::Root`] attaches again, under a new epoch.
//! When a call on an object handle reports it, the worker first probes the root once, inside the
//! same request (`IDispatch::GetTypeInfoCount`, a real round trip that changes nothing): if the
//! root answers, or refuses as busy (only a live server refuses), only that handle is released
//! and the call fails with [`AutomationError::ObjectGone`], keeping the root, every other handle
//! and the epoch; otherwise it is the full disconnect above, with the original error. A
//! disconnect noticed while converting the result of a call on a handle follows the same rule
//! but releases no handle: the object that went away was the result, and the target answered.
//! Because a cut-off proxy sometimes answers a plain `E_NOINTERFACE` instead of a server-gone
//! code, an `E_NOINTERFACE` from a member call, `type_name` or `type_identity` on a handle is
//! only a candidate: the worker probes the handle itself, and only a gone answer goes on to the
//! root probe; a live
//! or busy handle keeps its handle and the call fails with [`AutomationError::Com`]. An
//! exception whose `scode` is a server-gone code (a live Solid Edge raises some as plain
//! refusals) is a candidate too, on the root as on a handle: the called object is probed, and
//! unless it is gone the call fails with the plain [`AutomationError::Exception`]. A busy
//! probe counts as alive because the other choice would drop every live handle on a merely busy
//! server, while releasing the one handle that already reported its object gone can never leave a
//! handle naming a wrong object. No probe is made once the caller has timed out: a candidate
//! then keeps its original error and its handle, and a server-gone code from a handle releases
//! only that handle, as after a busy probe. `worker.rs` has the details.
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
//! `DISPID_PROPERTYPUT`). Named arguments are not offered. A put whose value is one
//! object goes as `DISPATCH_PROPERTYPUT` too: Solid Edge takes it and refuses
//! `DISPATCH_PROPERTYPUTREF` (measured on Solid Edge 2026), which is not offered. A put of an
//! array holding objects is refused ([`AutomationError::ObjectPutRefused`]). The locale is
//! `LOCALE_USER_DEFAULT`.
//!
//! # Type information
//!
//! [`Session::type_name`] reads the name of an object's type from `IDispatch::GetTypeInfo`;
//! [`Session::type_identity`] reads that name and the name of the type library that holds the
//! type ([`TypeIdentity`]), because one server can define a type of the same name in several
//! libraries. Both answer `None` for an object that offers no type information, cap each name at
//! [`MAX_INFO_UNITS`] UTF-16 units, and follow the gone-candidate rule below on a handle.
//!
//! # Values
//!
//! See [`Value`] for the `VARTYPE` table. Strings are capped at [`MAX_STRING_UNITS`] UTF-16 units,
//! the strings of one request or result at [`MAX_TOTAL_STRING_UNITS`], array elements at
//! [`MAX_ARRAY_ELEMENTS`] per request or result. `VT_DATE` stays the OLE `f64`
//! ([`OleDate::to_civil`] converts it); `VT_CY` and `VT_DECIMAL` are kept exactly
//! ([`Currency`], [`Decimal`]) rather than rounded to `f64` or refused, because properties of
//! those types exist and an exact value costs nothing. Deliberately unsupported, as
//! [`AutomationError::UnsupportedType`]: a `VT_BYREF` result, arrays of more than one dimension
//! or of arrays, `VT_RECORD`, `VT_UNKNOWN` without `IDispatch`, and every other `VARTYPE` not in
//! the table.
//!
//! # By-reference arguments
//!
//! [`Session::call_by_ref`] calls a method with some arguments passed by reference
//! ([`Argument::ByRef`]), for `out` and `in out` parameters, and answers the return value and
//! each by-reference argument as the server left it ([`CallOutputs`]). The caller names the type
//! each one points at ([`ByRefKind`]: `VT_R8`, `VT_R4`, `VT_I4`, `VT_UI4`, `VT_I2`, `VT_UI1`,
//! `VT_BOOL`, `VT_BSTR`, `VT_DISPATCH` or `VT_VARIANT`, or a one-dimensional array of one of
//! them) and may give a start value. The storage is owned by the worker for the call and freed
//! afterwards on every path; `byref.rs` has the details.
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
//! # Busy retry
//!
//! The worker registers a COM message filter (`IMessageFilter`) on its thread right after it
//! enters the apartment, and revokes it, putting back the previous one, before it leaves, on
//! every exit path. A call the server refuses with `SERVERCALL_RETRYLATER` (Solid Edge does while
//! a modal dialog is open, among other states) is retried silently, waiting from
//! [`RETRY_MIN_DELAY`] and doubling up to [`RETRY_MAX_DELAY`], until the request's retry budget
//! ends; the call then fails with [`AutomationError::ServerBusy`]. The budget is inside the
//! request's timeout, never added to it: it ends a tenth of the timeout (at most
//! [`MAX_REPLY_MARGIN`]) before the caller stops waiting, so the caller gets `ServerBusy`, not
//! `Timeout`, and the worker is free again. A refusal with `SERVERCALL_REJECTED` is not retried,
//! nor is anything once the caller has given up. No dialog is ever shown: pending window messages
//! are answered `PENDINGMSG_WAITDEFPROCESS` (keep waiting) and calls into the worker's apartment
//! `SERVERCALL_ISHANDLED`, so a server's nested callback cannot deadlock against the worker. A
//! call that is accepted but does not return is not the filter's business: the timeout and busy
//! rules above apply. `filter.rs` gives each decision with the documentation it rests on.
//!
//! # Dialog probe
//!
//! At every attach the worker reads the root's `hWnd` property once (Solid Edge's application
//! object has it, as a `VT_I4`) and keeps it as a plain integer with the process that owns the
//! window. [`Session::dialog_state`] then asks the window manager, on the calling thread and
//! without the worker, whether that window is enabled, hung (`IsHungAppWindow`) or disabled
//! behind an enabled, visible popup it owns, the modal dialog, whose title and class it reads
//! (at most [`MAX_TITLE_UNITS`] and [`MAX_CLASS_UNITS`] UTF-16 units): a [`DialogState`]. It works
//! while the worker is stuck in a call, so a tool can follow a `Timeout`, `Busy` or `ServerBusy`
//! ([`AutomationError::is_unresponsive`]) with "Solid Edge is waiting on a dialog titled ...".
//! The probe only reads window-manager state and sends no window a message (`window.rs` lists the
//! calls and why the title comes from `InternalGetWindowText`). Its limits: a dialog owned by
//! another top-level window than the main one reads as [`DialogState::Disabled`]; a modeless
//! popup over an enabled window is not a dialog; before an attach, after a disconnect, when the
//! root has no `hWnd` or when the window is gone (or its handle now belongs to another process)
//! the answer is [`DialogState::Unknown`].
//!
//! # Errors
//!
//! | `HRESULT` | [`AutomationError`] |
//! |---|---|
//! | `MK_E_UNAVAILABLE` from `GetActiveObject` | `NotRunning` |
//! | `CO_E_CLASSSTRING`, `REGDB_E_CLASSNOTREG` from `CLSIDFromProgID` | `UnknownProgId` |
//! | any other attach failure | `AttachFailed` |
//! | `REGDB_E_CLASSNOTREG` from `CoCreateInstance` ([`CreatedObject`]) | `UnknownProgId` |
//! | any other `CoCreateInstance` failure | `CreateFailed` |
//! | `DISP_E_UNKNOWNNAME`, `DISP_E_MEMBERNOTFOUND` | `MemberNotFound` |
//! | `DISP_E_BADPARAMCOUNT`, `DISP_E_PARAMNOTOPTIONAL` | `BadArgumentCount` |
//! | `DISP_E_TYPEMISMATCH` (with `puArgErr`), `DISP_E_OVERFLOW`, `DISP_E_BADVARTYPE` | `TypeMismatch` |
//! | `DISP_E_PARAMNOTFOUND` (with `puArgErr`) | `ParameterNotFound` |
//! | `DISP_E_EXCEPTION` | `Exception` (source, description, `wCode`, `scode`, after the deferred fill-in); with a server-gone `scode`, `Disconnected` or `ObjectGone` only when a probe of the called object says it is gone |
//! | `RPC_E_CALL_REJECTED`, `RPC_E_SERVERCALL_RETRYLATER` | `ServerBusy` |
//! | `RPC_E_DISCONNECTED`, `CO_E_OBJNOTCONNECTED`, `RPC_E_SERVER_DIED`, `RPC_E_SERVER_DIED_DNE`, `RPC_E_CONNECTION_TERMINATED`, `CO_E_SERVER_STOPPING`, `RPC_S_SERVER_UNAVAILABLE`, `RPC_S_CALL_FAILED`, `RPC_S_CALL_FAILED_DNE`, `RPC_E_INVALID_OBJECT` | `Disconnected` on the root, or when the root probe fails; `ObjectGone` on an object handle whose root still answers |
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
mod array_kind;
#[allow(unsafe_code)]
mod byref;
mod byref_call;
#[allow(unsafe_code)]
mod connect;
#[allow(unsafe_code)]
mod filter;
mod gone;
#[allow(unsafe_code)]
mod identity;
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

#[cfg(test)]
#[allow(unsafe_code)]
mod object_array_tests;

#[cfg(test)]
#[allow(unsafe_code)]
mod byref_tests;

pub use byref::{Argument, ByRef, ByRefElement, ByRefKind, CallOutputs};
pub use connect::{
    ActiveObject, Connector, CreatedObject, DESIGN_MANAGER_PROG_ID, MAX_PROG_ID_LEN,
    SOLID_EDGE_PROG_ID,
};
pub use error::{Access, AutomationError, StartCause};
pub use filter::{MAX_REPLY_MARGIN, RETRY_MAX_DELAY, RETRY_MIN_DELAY};
pub use handles::DEFAULT_MAX_HANDLES;
pub use identity::TypeIdentity;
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
