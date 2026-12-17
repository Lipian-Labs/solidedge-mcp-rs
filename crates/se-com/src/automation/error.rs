// SPDX-License-Identifier: MIT OR Apache-2.0
//! The one error type of the automation backend.

use std::error::Error;
use std::fmt;
use std::io;
use std::time::Duration;

use super::value::Handle;

/// Which kind of `IDispatch::Invoke` a request made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// A property read, `DISPATCH_PROPERTYGET`.
    Get,
    /// A method call, `DISPATCH_METHOD`.
    Call,
    /// A property write, `DISPATCH_PROPERTYPUT`.
    Put,
}

impl fmt::Display for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Get => "property get",
            Self::Call => "method call",
            Self::Put => "property put",
        })
    }
}

/// Why a [`Session`](super::Session) could not start its worker.
#[derive(Debug)]
#[non_exhaustive]
pub enum StartCause {
    /// A COM or Win32 call failed (`CoInitializeEx`, `CreateEventW`).
    Com(windows::core::Error),
    /// The operating system refused to start the thread.
    Spawn(io::Error),
}

impl fmt::Display for StartCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Com(e) => write!(f, "HRESULT {:#010X}", e.code().0),
            Self::Spawn(e) => write!(f, "{e}"),
        }
    }
}

impl Error for StartCause {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Com(e) => Some(e),
            Self::Spawn(e) => Some(e),
        }
    }
}

/// Why an automation request failed.
///
/// Argument positions count from 0 in the order the caller passed them; for a put, the value
/// counts as the position after the last argument.
#[derive(Debug)]
#[non_exhaustive]
pub enum AutomationError {
    /// The server is not running: `GetActiveObject` found nothing registered (`MK_E_UNAVAILABLE`).
    /// The backend never launches a server, so the user has to start it.
    NotRunning {
        /// The ProgID asked for.
        prog_id: String,
    },
    /// The ProgID is not registered on this machine (`CLSIDFromProgID` failed).
    UnknownProgId {
        /// The ProgID asked for.
        prog_id: String,
        /// The failure, with its `HRESULT`.
        source: windows::core::Error,
    },
    /// Attaching failed for another reason: the running object refused `IDispatch`, or
    /// `GetActiveObject` failed with an unexpected `HRESULT`.
    AttachFailed {
        /// The ProgID asked for.
        prog_id: String,
        /// The failure, with its `HRESULT`.
        source: windows::core::Error,
    },
    /// Creating the object of a helper server failed (`CoCreateInstance` of a
    /// [`CreatedObject`](super::CreatedObject)): the server could not be started, refused, or
    /// did not offer `IDispatch`.
    CreateFailed {
        /// The ProgID asked for.
        prog_id: String,
        /// The failure, with its `HRESULT`.
        source: windows::core::Error,
    },
    /// COM could not be initialised on the worker thread, or the thread could not be started.
    WorkerStart {
        /// What failed.
        context: String,
        /// The failure: a COM error with its `HRESULT`, or the operating system's error.
        source: StartCause,
    },
    /// The object has no member of that name (`DISP_E_UNKNOWNNAME`), or none usable with this
    /// kind of access (`DISP_E_MEMBERNOTFOUND`, for example a put on a read-only property).
    MemberNotFound {
        /// The member name.
        member: String,
        /// The access that was refused.
        access: Access,
        /// The `HRESULT` the server returned.
        hresult: i32,
    },
    /// The member takes a different number of arguments (`DISP_E_BADPARAMCOUNT`), or a required
    /// one is missing (`DISP_E_PARAMNOTOPTIONAL`).
    BadArgumentCount {
        /// The member name.
        member: String,
        /// How many arguments were sent, a put's value included.
        given: usize,
        /// The `HRESULT` the server returned (`DISP_E_BADPARAMCOUNT` or
        /// `DISP_E_PARAMNOTOPTIONAL`).
        hresult: i32,
    },
    /// An argument has a type the member does not accept and could not be converted
    /// (`DISP_E_TYPEMISMATCH`, `DISP_E_OVERFLOW`, `DISP_E_BADVARTYPE`).
    TypeMismatch {
        /// The member name.
        member: String,
        /// The argument the server named (`puArgErr`), when it named one.
        argument: Option<usize>,
        /// The `HRESULT` the server returned.
        hresult: i32,
    },
    /// The server reported that an argument does not match any of its parameters
    /// (`DISP_E_PARAMNOTFOUND`).
    ParameterNotFound {
        /// The member name.
        member: String,
        /// The argument the server named (`puArgErr`), when it named one.
        argument: Option<usize>,
        /// The `HRESULT` the server returned.
        hresult: i32,
    },
    /// The member raised an exception (`DISP_E_EXCEPTION`), with what its `EXCEPINFO` said.
    Exception {
        /// The member name.
        member: String,
        /// Where the error came from, as the server named it.
        source: Option<String>,
        /// The server's description.
        description: Option<String>,
        /// The server's own error code (`wCode`); 0 when it used `scode` instead.
        code: u16,
        /// The `HRESULT` describing the error (`scode`); 0 when it used `code` instead.
        scode: i32,
    },
    /// The session dropped its connection during this request: a server-gone `HRESULT` on the
    /// root, or on an object handle when the root then failed its probe too (see
    /// [`AutomationError::ObjectGone`]). This does not prove that the server exited: a root probe
    /// that fails in any other way also ends here. The session has released the root and every
    /// handle; [`Session::attach`](super::Session::attach) or the next request on the root
    /// ([`Target::Root`](super::Target::Root)) attaches again, under a new epoch, while
    /// [`Session::status`](super::Session::status) never attaches and a request on a handle from
    /// before is [`AutomationError::StaleHandle`].
    Disconnected {
        /// The member being called, or what the worker was doing.
        member: String,
        /// The `HRESULT` that showed it.
        hresult: i32,
    },
    /// One object went away while the server lives: a call on an object handle (or the
    /// conversion of an object it returned) failed with a server-gone `HRESULT`, or with an
    /// `E_NOINTERFACE` or an exception with a server-gone `scode` that a probe of the handle
    /// confirmed, and the root object still answered a probe (or refused it as busy, which only a
    /// live server does). The
    /// handle the call was made on has been released and is stale from now on (when the object
    /// that went away was one the call returned, it was never given a handle and the target stays
    /// live). Every other handle and the root stay as they were: same epoch, no reattach. A
    /// Solid Edge example: a document object after its document was closed.
    ObjectGone {
        /// The member being called, or what the worker was doing.
        member: String,
        /// The `HRESULT` the call failed with.
        hresult: i32,
    },
    /// The request did not finish within its timeout. When it was already running, the worker
    /// stays busy with it until the server answers (see [`AutomationError::Busy`]).
    Timeout {
        /// The member asked for.
        member: String,
        /// How long the caller waited.
        waited: Duration,
    },
    /// An earlier request timed out while its call was running, and that call has still not
    /// returned. Requests fail at once until it does; nothing is queued behind it.
    Busy {
        /// The member of the stuck call.
        member: String,
        /// How long it has run so far.
        running_for: Duration,
    },
    /// The server refused the call as busy (`RPC_E_SERVERCALL_RETRYLATER`, or
    /// `RPC_E_CALL_REJECTED` once the worker's message filter stopped retrying) and kept refusing
    /// until the request's retry budget, a margin inside its timeout, ran out; or it rejected the
    /// call outright (`SERVERCALL_REJECTED`), which is not retried. The call did not run and the
    /// worker is free. Solid Edge refuses calls while it shows a modal dialog, among other states;
    /// [`Session::dialog_state`](super::Session::dialog_state) tells.
    ServerBusy {
        /// The member asked for.
        member: String,
        /// How long the request had run when it gave up.
        waited: Duration,
        /// The `HRESULT` the call failed with.
        hresult: i32,
    },
    /// The worker's request queue is full; the caller may retry later.
    QueueFull {
        /// The queue's capacity.
        capacity: usize,
    },
    /// The handle is not live: released, from before a reconnect, or from another session.
    StaleHandle {
        /// The handle.
        handle: Handle,
    },
    /// The handle table holds its maximum number of live handles; release some first.
    HandleTableFull {
        /// The table's cap.
        limit: usize,
    },
    /// A value has a type the backend does not convert yet (by-reference values, arrays of more
    /// than one dimension, records, nested arrays and the rest; see the module docs).
    UnsupportedType {
        /// The `VARTYPE`, including flag bits such as `VT_BYREF` and `VT_ARRAY`.
        vartype: u16,
        /// Where it occurred.
        context: String,
    },
    /// A value does not fit the type it has to be converted to.
    OutOfRange {
        /// What did not fit.
        context: String,
    },
    /// A string, array or result is over one of the backend's caps.
    TooLarge {
        /// What was counted.
        what: &'static str,
        /// The size found.
        size: u64,
        /// The cap.
        limit: u64,
    },
    /// A member name or ProgID was refused before any COM call.
    InvalidName {
        /// The name, cut to a safe length.
        name: String,
        /// Why it was refused.
        reason: &'static str,
    },
    /// More arguments than the backend passes.
    TooManyArguments {
        /// How many were passed.
        given: usize,
        /// The cap.
        limit: usize,
    },
    /// A put whose value is (or contains) an object. That would need `DISPATCH_PROPERTYPUTREF`,
    /// which the backend does not use.
    ObjectPutRefused {
        /// The member name.
        member: String,
    },
    /// The worker thread is gone (it stopped or failed), so the request cannot be served.
    WorkerGone,
    /// Any other COM failure.
    Com {
        /// The `HRESULT`.
        hresult: i32,
        /// What was being done.
        context: String,
        /// The failure as COM reported it.
        source: windows::core::Error,
    },
}

impl AutomationError {
    /// The `HRESULT` behind the error, when there is one.
    #[must_use]
    pub fn hresult(&self) -> Option<i32> {
        match self {
            Self::UnknownProgId { source, .. }
            | Self::AttachFailed { source, .. }
            | Self::CreateFailed { source, .. } => Some(source.code().0),
            Self::WorkerStart { source: StartCause::Com(e), .. } => Some(e.code().0),
            Self::MemberNotFound { hresult, .. }
            | Self::BadArgumentCount { hresult, .. }
            | Self::ParameterNotFound { hresult, .. }
            | Self::TypeMismatch { hresult, .. }
            | Self::Disconnected { hresult, .. }
            | Self::ObjectGone { hresult, .. }
            | Self::ServerBusy { hresult, .. }
            | Self::Com { hresult, .. } => Some(*hresult),
            Self::Exception { scode, .. } if *scode != 0 => Some(*scode),
            _ => None,
        }
    }

    /// Whether the server did not answer in time or refused as busy: [`AutomationError::Timeout`],
    /// [`AutomationError::Busy`] or [`AutomationError::ServerBusy`]. After one of these,
    /// [`Session::dialog_state`](super::Session::dialog_state) says whether a dialog is the reason.
    #[must_use]
    pub fn is_unresponsive(&self) -> bool {
        matches!(self, Self::Timeout { .. } | Self::Busy { .. } | Self::ServerBusy { .. })
    }
}

fn position(argument: Option<usize>) -> String {
    argument.map_or_else(String::new, |a| format!(" (argument {a})"))
}

impl fmt::Display for AutomationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning { prog_id } => write!(f, "{prog_id} is not running; start it first"),
            Self::UnknownProgId { prog_id, source } => write!(
                f,
                "{prog_id} is not registered on this machine (HRESULT {:#010X})",
                source.code().0
            ),
            Self::AttachFailed { prog_id, source } => write!(
                f,
                "cannot attach to the running {prog_id} (HRESULT {:#010X})",
                source.code().0
            ),
            Self::CreateFailed { prog_id, source } => write!(
                f,
                "cannot create an object of {prog_id} (HRESULT {:#010X})",
                source.code().0
            ),
            Self::WorkerStart { context, source } => {
                write!(f, "cannot start the COM worker: {context} ({source})")
            }
            Self::MemberNotFound { member, access, .. } => {
                write!(f, "no member {member} usable as a {access}")
            }
            Self::BadArgumentCount { member, given, .. } => {
                write!(f, "{member} does not take {given} argument(s)")
            }
            Self::TypeMismatch { member, argument, hresult } => write!(
                f,
                "{member}: an argument has the wrong type{} (HRESULT {hresult:#010X})",
                position(*argument)
            ),
            Self::ParameterNotFound { member, argument, .. } => {
                write!(f, "{member}: an argument matches no parameter{}", position(*argument))
            }
            Self::Exception { member, source, description, code, scode } => {
                write!(f, "{member} raised an exception")?;
                if let Some(source) = source {
                    write!(f, " from {source}")?;
                }
                if let Some(description) = description {
                    write!(f, ": {description}")?;
                }
                if *scode != 0 {
                    write!(f, " (HRESULT {scode:#010X})")
                } else {
                    write!(f, " (code {code})")
                }
            }
            Self::Disconnected { member, hresult } => write!(
                f,
                "the connection was dropped during {member} (HRESULT {hresult:#010X}); every handle was released, and attach or the next request on the root attaches again"
            ),
            Self::ObjectGone { member, hresult } => write!(
                f,
                "an object went away during {member} (HRESULT {hresult:#010X}); the server is still there and so are the other handles"
            ),
            Self::Timeout { member, waited } => {
                write!(f, "{member} did not answer within {} ms", waited.as_millis())
            }
            Self::Busy { member, running_for } => write!(
                f,
                "busy: an earlier call to {member} timed out and has been running for {} ms",
                running_for.as_millis()
            ),
            Self::ServerBusy { member, waited, hresult } => write!(
                f,
                "{member}: the server refused the call as busy for {} ms (HRESULT {hresult:#010X}); it may be waiting on a dialog",
                waited.as_millis()
            ),
            Self::QueueFull { capacity } => {
                write!(f, "the COM worker's queue is full ({capacity} requests)")
            }
            Self::StaleHandle { handle } => write!(f, "handle {handle} is no longer valid"),
            Self::HandleTableFull { limit } => {
                write!(f, "too many live handles (limit {limit}); release some first")
            }
            Self::UnsupportedType { vartype, context } => {
                write!(f, "unsupported VARIANT type {vartype:#06X} in {context}")
            }
            Self::OutOfRange { context } => write!(f, "value out of range: {context}"),
            Self::TooLarge { what, size, limit } => {
                write!(f, "{what} is too large: {size}, the limit is {limit}")
            }
            Self::InvalidName { name, reason } => write!(f, "invalid name {name:?}: {reason}"),
            Self::TooManyArguments { given, limit } => {
                write!(f, "{given} arguments passed, at most {limit} are allowed")
            }
            Self::ObjectPutRefused { member } => write!(
                f,
                "{member}: putting an object value is not supported (it would need DISPATCH_PROPERTYPUTREF)"
            ),
            Self::WorkerGone => f.write_str("the COM worker thread is gone"),
            Self::Com { hresult, context, .. } => {
                write!(f, "COM call failed: {context} (HRESULT {hresult:#010X})")
            }
        }
    }
}

impl Error for AutomationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::UnknownProgId { source, .. }
            | Self::AttachFailed { source, .. }
            | Self::CreateFailed { source, .. }
            | Self::Com { source, .. } => Some(source),
            // The underlying error itself, COM's or the operating system's.
            Self::WorkerStart { source, .. } => source.source(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_start_keeps_its_cause() {
        let io = AutomationError::WorkerStart {
            context: "spawning the thread".to_owned(),
            source: StartCause::Spawn(io::Error::new(io::ErrorKind::OutOfMemory, "no room")),
        };
        let cause = io.source().unwrap();
        assert_eq!(cause.downcast_ref::<io::Error>().unwrap().kind(), io::ErrorKind::OutOfMemory);
        assert_eq!(io.hresult(), None);
        assert!(io.to_string().contains("no room"), "{io}");
        let hr = windows::Win32::Foundation::E_OUTOFMEMORY;
        let com = AutomationError::WorkerStart {
            context: "CreateEventW".to_owned(),
            source: StartCause::Com(hr.into()),
        };
        assert_eq!(com.hresult(), Some(hr.0));
        assert!(com.source().unwrap().downcast_ref::<windows::core::Error>().is_some());
        assert!(com.to_string().contains("0x8007000E"), "{com}");
    }

    #[test]
    fn server_busy_keeps_its_hresult_and_counts_as_unresponsive() {
        let hr = windows::Win32::Foundation::RPC_E_CALL_REJECTED.0;
        let busy = AutomationError::ServerBusy {
            member: "Documents".to_owned(),
            waited: Duration::from_millis(1500),
            hresult: hr,
        };
        assert_eq!(busy.hresult(), Some(hr));
        let text = busy.to_string();
        assert!(text.contains("Documents") && text.contains("1500 ms"), "{text}");
        assert!(text.contains("0x80010001"), "{text}");
        assert!(busy.is_unresponsive());
        let timeout = AutomationError::Timeout { member: "x".to_owned(), waited: Duration::ZERO };
        assert!(timeout.is_unresponsive());
        let busy = AutomationError::Busy { member: "x".to_owned(), running_for: Duration::ZERO };
        assert!(busy.is_unresponsive());
        assert!(!AutomationError::WorkerGone.is_unresponsive());
    }

    #[test]
    fn object_gone_keeps_its_hresult_and_is_not_unresponsive() {
        let hr = windows::Win32::Foundation::RPC_E_DISCONNECTED.0;
        let gone = AutomationError::ObjectGone { member: "Name".to_owned(), hresult: hr };
        assert_eq!(gone.hresult(), Some(hr));
        assert!(!gone.is_unresponsive());
        let text = gone.to_string();
        assert!(text.contains("Name") && text.contains("0x80010108"), "{text}");
        assert!(gone.source().is_none());
    }
}
