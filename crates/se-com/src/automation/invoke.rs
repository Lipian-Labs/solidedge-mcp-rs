// SPDX-License-Identifier: MIT OR Apache-2.0
//! Late-bound calls through `IDispatch`: name validation, `GetIDsOfNames`, `Invoke` with the
//! right flags and argument order, `EXCEPINFO`, and the `HRESULT` -> [`AutomationError`] mapping.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{
    CO_E_OBJNOTCONNECTED, CO_E_SERVER_STOPPING, DISP_E_BADPARAMCOUNT, DISP_E_BADVARTYPE,
    DISP_E_EXCEPTION, DISP_E_MEMBERNOTFOUND, DISP_E_OVERFLOW, DISP_E_PARAMNOTFOUND,
    DISP_E_PARAMNOTOPTIONAL, DISP_E_TYPEMISMATCH, DISP_E_UNKNOWNNAME, E_NOINTERFACE, E_NOTIMPL,
    RPC_E_CALL_REJECTED, RPC_E_CONNECTION_TERMINATED, RPC_E_DISCONNECTED, RPC_E_INVALID_OBJECT,
    RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE, RPC_E_SERVERCALL_RETRYLATER, TYPE_E_ELEMENTNOTFOUND,
};
use windows::Win32::System::Com::{
    DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS,
    EXCEPINFO, IDispatch, ITypeInfo,
};
use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
use windows::core::{BSTR, GUID, HRESULT, PCWSTR};

use super::error::{Access, AutomationError};
use super::filter;
use super::variant::OwnedVariant;

/// The longest member name accepted, in characters.
pub const MAX_NAME_LEN: usize = 128;
/// The most positional arguments one request may pass.
pub const MAX_ARGUMENTS: usize = 32;
/// The longest string kept from an `EXCEPINFO` field or a type name, in UTF-16 units.
pub const MAX_INFO_UNITS: usize = 4096;

/// `LOCALE_USER_DEFAULT`, the locale passed to `GetIDsOfNames` and `Invoke`, as Visual Basic and
/// scripting clients do; servers use it to coerce strings and numbers.
const LOCALE_USER_DEFAULT: u32 = 0x0400;
/// `MEMBERID_NIL`: asks `GetDocumentation` about the type (or library) itself.
pub(crate) const MEMBERID_NIL: i32 = -1;
/// What the errors of [`type_name`] and `identity::type_identity` name as the member.
pub(crate) const TYPE_INFORMATION: &str = "type information";

/// `HRESULT_FROM_WIN32(RPC_S_SERVER_UNAVAILABLE)`: the server process is gone.
pub(crate) const RPC_SERVER_UNAVAILABLE: HRESULT = HRESULT(0x8007_06BA_u32 as i32);
/// `HRESULT_FROM_WIN32(RPC_S_CALL_FAILED)`: the call failed, typically because the server died
/// while it ran.
pub(crate) const RPC_CALL_FAILED: HRESULT = HRESULT(0x8007_06BE_u32 as i32);
/// `HRESULT_FROM_WIN32(RPC_S_CALL_FAILED_DNE)`: the call failed and did not execute.
pub(crate) const RPC_CALL_FAILED_DNE: HRESULT = HRESULT(0x8007_06BF_u32 as i32);

/// The `HRESULT`s that mean the server (or the object's stub in it) is gone: on the root, every
/// proxy this session holds is dead; on another object, the worker probes the root before it
/// decides (see `worker.rs`). From Microsoft's COM error documentation: `RPC_E_DISCONNECTED` (the
/// object disconnected from its clients), `CO_E_OBJNOTCONNECTED` (not connected to the server),
/// `RPC_E_SERVER_DIED` / `RPC_E_SERVER_DIED_DNE` (the server died during the call),
/// `RPC_E_CONNECTION_TERMINATED`, `CO_E_SERVER_STOPPING` (the server is shutting down), and the
/// RPC transport errors `RPC_S_SERVER_UNAVAILABLE`, `RPC_S_CALL_FAILED` and
/// `RPC_S_CALL_FAILED_DNE` as `HRESULT`s. `RPC_E_INVALID_OBJECT` ("the requested object does not
/// exist") was found by experiment: it is what a proxy reports when asked for a new interface
/// after its object was disconnected with `CoDisconnectObject`.
pub(crate) const DISCONNECT_HRESULTS: [HRESULT; 10] = [
    RPC_E_DISCONNECTED,
    CO_E_OBJNOTCONNECTED,
    RPC_E_SERVER_DIED,
    RPC_E_SERVER_DIED_DNE,
    RPC_E_CONNECTION_TERMINATED,
    CO_E_SERVER_STOPPING,
    RPC_SERVER_UNAVAILABLE,
    RPC_CALL_FAILED,
    RPC_CALL_FAILED_DNE,
    RPC_E_INVALID_OBJECT,
];

/// Whether an `HRESULT` means the server is gone.
pub(crate) fn is_disconnect(hr: HRESULT) -> bool {
    DISCONNECT_HRESULTS.contains(&hr)
}

/// Whether an `HRESULT` means the server refused the call as busy: `RPC_E_SERVERCALL_RETRYLATER`
/// (no filter retried it) or `RPC_E_CALL_REJECTED` (the message filter gave up, or the server
/// answered `SERVERCALL_REJECTED`).
pub(crate) fn is_server_busy(hr: HRESULT) -> bool {
    hr == RPC_E_CALL_REJECTED || hr == RPC_E_SERVERCALL_RETRYLATER
}

/// What an object answered to [`probe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Liveness {
    /// It answered: the object (and its server) lives.
    Alive,
    /// It refused the probe as busy ([`is_server_busy`]): the server lives (only a running
    /// server's message filter refuses), but it would not say more within the request's budget.
    Busy,
    /// It failed with a server-gone `HRESULT` ([`is_disconnect`]) or with `E_NOINTERFACE`: the
    /// object is gone (and, on the root, the server). `GetTypeInfoCount` is part of every
    /// `IDispatch`, so a live object has no reason to answer `E_NOINTERFACE`; a cut-off proxy may
    /// (see [`gone_candidate`]).
    Gone,
    /// It failed any other way.
    Failed,
}

/// Asks an object whether it is still there, with `IDispatch::GetTypeInfoCount`: the root, to
/// tell one object gone from the server gone, and the object a call was made on, to tell a dead
/// object from a live one that answered with a misleading code (see [`gone_candidate`]).
///
/// Why this call: it exists on every `IDispatch`, so it needs no knowledge of the server's
/// members; it only returns a count and changes nothing; and on a proxy it is not answered
/// locally (unlike `AddRef`, `Release` and a repeated `QueryInterface`, which the proxy caches) but
/// goes to the server as a real call, through the server's message filter. The tests
/// `the_root_probe_crosses_the_apartment` (a refusing server counts the probe) and
/// `the_root_probe_fails_on_a_disconnected_root` (a cut-off root fails it with a server-gone
/// code) show both. It runs on the worker inside the request, so the worker's message filter
/// retries a busy refusal only within the request's own retry budget.
pub(crate) fn probe(object: &IDispatch) -> Liveness {
    // SAFETY: `object` is a live interface owned by the caller; the call only returns a count.
    match unsafe { object.GetTypeInfoCount() } {
        Ok(_) => Liveness::Alive,
        Err(e) if is_disconnect(e.code()) || e.code() == E_NOINTERFACE => Liveness::Gone,
        Err(e) if is_server_busy(e.code()) => Liveness::Busy,
        Err(_) => Liveness::Failed,
    }
}

/// Whether `error`, from a member call or [`type_name`] on an object, may mean that the object
/// is gone although no server-gone `HRESULT` came back from the call itself; if so, the code to
/// report when a [`probe`] of that object confirms it. Only [`Liveness::Gone`] confirms: the
/// worker keeps the original error for any other answer, so a live object loses nothing.
///
/// Two cases:
///
/// - A plain `E_NOINTERFACE`, on an object handle only (`on_handle`). A call through a proxy
///   whose object was cut off with `CoDisconnectObject` mostly fails with `RPC_E_DISCONNECTED`,
///   but not always: in the run recorded on the pull request of issue #39 it answered
///   `E_NOINTERFACE` 31 times in 400. A healthy object can also return `E_NOINTERFACE` from a
///   member, and nothing in the error tells the two apart. The `E_NOINTERFACE` of the result
///   conversion means the result is no automation object and never gets here.
/// - An exception (`DISP_E_EXCEPTION`) whose `scode` is a server-gone code, on the root or a
///   handle. The server answered, so it ran; and a live Solid Edge 2026 was seen raising such
///   codes as plain refusals (a variable formula that would make a cycle, `RPC_E_SERVER_DIED`;
///   an unknown name in a formula, `RPC_E_CONNECTION_TERMINATED`) and working on afterwards.
pub(crate) fn gone_candidate(error: &AutomationError, on_handle: bool) -> Option<i32> {
    match error {
        AutomationError::Com { hresult, .. } if on_handle && *hresult == E_NOINTERFACE.0 => {
            Some(*hresult)
        }
        AutomationError::Exception { scode, .. } if is_disconnect(HRESULT(*scode)) => Some(*scode),
        _ => None,
    }
}

/// Cuts a name for an error message.
fn shown(name: &str) -> String {
    name.chars().take(MAX_NAME_LEN).collect()
}

/// Checks a member name before it reaches `GetIDsOfNames`: 1 to [`MAX_NAME_LEN`] characters,
/// ASCII letters, digits and `_`, starting with a letter or `_`.
pub(crate) fn validate_name(name: &str) -> Result<(), AutomationError> {
    let refuse = |reason| Err(AutomationError::InvalidName { name: shown(name), reason });
    let Some(first) = name.chars().next() else {
        return refuse("empty");
    };
    if name.len() > MAX_NAME_LEN {
        return refuse("longer than 128 characters");
    }
    if !(first.is_ascii_alphabetic() || first == '_') {
        return refuse("must start with an ASCII letter or _");
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return refuse("only ASCII letters, digits and _ are allowed");
    }
    Ok(())
}

/// Turns an `HRESULT` from `GetIDsOfNames` or `Invoke` into the error for this member, other than
/// `DISP_E_EXCEPTION` (see [`ExcepInfo`]).
pub(crate) fn map_hresult(
    error: windows::core::Error,
    member: &str,
    access: Access,
    given: usize,
    argument: Option<usize>,
    context: &str,
) -> AutomationError {
    let hr = error.code();
    let member = member.to_owned();
    if is_disconnect(hr) {
        AutomationError::Disconnected { member, hresult: hr.0 }
    } else if is_server_busy(hr) {
        AutomationError::ServerBusy { member, waited: filter::waited(), hresult: hr.0 }
    } else if hr == DISP_E_UNKNOWNNAME || hr == DISP_E_MEMBERNOTFOUND {
        AutomationError::MemberNotFound { member, access, hresult: hr.0 }
    } else if hr == DISP_E_BADPARAMCOUNT || hr == DISP_E_PARAMNOTOPTIONAL {
        AutomationError::BadArgumentCount { member, given, hresult: hr.0 }
    } else if hr == DISP_E_TYPEMISMATCH {
        AutomationError::TypeMismatch { member, argument, hresult: hr.0 }
    } else if hr == DISP_E_OVERFLOW || hr == DISP_E_BADVARTYPE {
        AutomationError::TypeMismatch { member, argument: None, hresult: hr.0 }
    } else if hr == DISP_E_PARAMNOTFOUND {
        AutomationError::ParameterNotFound { member, argument, hresult: hr.0 }
    } else {
        AutomationError::Com {
            hresult: hr.0,
            context: format!("{context} {member}"),
            source: error,
        }
    }
}

/// The member id of `name`.
pub(crate) fn dispid(
    disp: &IDispatch,
    name: &str,
    access: Access,
    given: usize,
) -> Result<i32, AutomationError> {
    validate_name(name)?;
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let names = [PCWSTR(wide.as_ptr())];
    let mut id = 0i32;
    // SAFETY: `names` holds one NUL-terminated UTF-16 string that outlives the call, `cnames` is
    // 1 and `rgdispid` points at one writable `i32`. `IID_NULL` is required by the interface.
    unsafe {
        disp.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, LOCALE_USER_DEFAULT, &raw mut id)
    }
    .map_err(|e| map_hresult(e, name, access, given, None, "looking up"))?;
    Ok(id)
}

/// An `EXCEPINFO` whose strings are freed exactly once, when it is dropped.
struct ExcepInfo(EXCEPINFO);

impl ExcepInfo {
    /// The error it describes, after running the deferred fill-in when the server set one.
    fn into_error(mut self, member: &str) -> AutomationError {
        if let Some(fill) = self.0.pfnDeferredFillIn {
            // SAFETY: the server set this callback for this very structure; it fills the fields
            // in place and returns an `HRESULT` that only says whether it did.
            let _ = unsafe { fill(&raw mut self.0) };
        }
        let text = |b: &BSTR| {
            let units: &[u16] = b;
            let kept = units.get(..units.len().min(MAX_INFO_UNITS)).unwrap_or_default();
            let s = String::from_utf16_lossy(kept).trim().to_owned();
            (!s.is_empty()).then_some(s)
        };
        AutomationError::Exception {
            member: member.to_owned(),
            source: text(&self.0.bstrSource),
            description: text(&self.0.bstrDescription),
            code: self.0.wCode,
            scode: self.0.scode,
        }
    }
}

impl Drop for ExcepInfo {
    fn drop(&mut self) {
        // SAFETY: the structure was zeroed before the call and the server put fresh BSTRs into
        // it (or left them null); this code owns them and drops each exactly once, here.
        unsafe {
            ManuallyDrop::drop(&mut self.0.bstrSource);
            ManuallyDrop::drop(&mut self.0.bstrDescription);
            ManuallyDrop::drop(&mut self.0.bstrHelpFile);
        }
    }
}

/// Calls `Invoke` on member `id`. `args` are in the caller's order; they are passed reversed, as
/// `DISPPARAMS` requires. For a put, `value` is the new value, passed first with the named
/// argument `DISPID_PROPERTYPUT`. Returns the result variant (`VT_EMPTY` for a put).
pub(crate) fn invoke(
    disp: &IDispatch,
    id: i32,
    name: &str,
    access: Access,
    args: Vec<OwnedVariant>,
    value: Option<OwnedVariant>,
) -> Result<OwnedVariant, AutomationError> {
    // The positional count, for mapping `puArgErr` back to the caller's order.
    let given = args.len();
    // `rgvarg` holds the arguments last to first; a put's value goes in front, at index 0.
    let mut rgvarg: Vec<OwnedVariant> = Vec::with_capacity(given.saturating_add(1));
    let put = value.is_some();
    rgvarg.extend(value);
    rgvarg.extend(args.into_iter().rev());
    let mut named = [DISPID_PROPERTYPUT];
    let flags: DISPATCH_FLAGS = match access {
        Access::Get => DISPATCH_PROPERTYGET,
        Access::Call => DISPATCH_METHOD,
        Access::Put => DISPATCH_PROPERTYPUT,
    };
    // What was sent, a put's value included: the count a bad-argument-count error reports.
    let sent = rgvarg.len();
    let params = DISPPARAMS {
        // `OwnedVariant` is `repr(transparent)` over `VARIANT`, so the vector is a `VARIANT` array.
        rgvarg: if rgvarg.is_empty() { std::ptr::null_mut() } else { rgvarg.as_mut_ptr().cast() },
        rgdispidNamedArgs: if put { named.as_mut_ptr() } else { std::ptr::null_mut() },
        cArgs: u32::try_from(rgvarg.len()).unwrap_or(u32::MAX),
        cNamedArgs: u32::from(put),
    };
    let mut result = OwnedVariant::empty();
    let mut excep = ExcepInfo(EXCEPINFO::default());
    // Out of range until the server sets it, so a server that names no argument blames none.
    let mut arg_err = u32::MAX;
    // SAFETY: `params` points at `rgvarg` (`cArgs` live variants) and, for a put, at one named
    // id; both outlive the call. The callee only reads the arguments; a by-reference one
    // (`byref.rs`) points at storage the caller owns and keeps alive past this call, and owns
    // nothing itself. They stay owned by `rgvarg` and are cleared once when it drops (clearing a
    // `VT_BYREF` variant leaves what it points at alone). `result` is `VT_EMPTY` and
    // owned by its guard; `excep` is zeroed and owned by its guard; `arg_err` is a live local.
    let outcome = unsafe {
        disp.Invoke(
            id,
            &GUID::zeroed(),
            LOCALE_USER_DEFAULT,
            flags,
            &raw const params,
            (!put).then_some(result.as_out()),
            Some(&raw mut excep.0),
            Some(&raw mut arg_err),
        )
    };
    drop(rgvarg);
    match outcome {
        Ok(()) => Ok(result),
        // An exception whose `scode` is a server-gone code stays an exception here: the server
        // answered, so the worker probes the object before it treats it as gone.
        Err(e) if e.code() == DISP_E_EXCEPTION => Err(excep.into_error(name)),
        Err(e) => {
            // `puArgErr` indexes `rgvarg`; turn it back into the caller's position (the put value
            // counts as the position after the last argument).
            let rg = usize::try_from(arg_err).ok();
            let argument = rg.and_then(|rg| {
                if put {
                    if rg == 0 { Some(given) } else { given.checked_sub(rg) }
                } else {
                    given.checked_sub(1).and_then(|last| last.checked_sub(rg))
                }
            });
            Err(map_hresult(e, name, access, sent, argument, "invoking"))
        }
    }
}

/// The error for a failed type-information call: a disconnect or a busy refusal as for a member
/// call (naming [`TYPE_INFORMATION`]), anything else [`AutomationError::Com`].
pub(crate) fn type_info_error(e: windows::core::Error) -> AutomationError {
    if is_disconnect(e.code()) {
        AutomationError::Disconnected { member: TYPE_INFORMATION.to_owned(), hresult: e.code().0 }
    } else if is_server_busy(e.code()) {
        AutomationError::ServerBusy {
            member: TYPE_INFORMATION.to_owned(),
            waited: filter::waited(),
            hresult: e.code().0,
        }
    } else {
        AutomationError::Com {
            hresult: e.code().0,
            context: "reading type information".to_owned(),
            source: e,
        }
    }
}

/// Whether a type-information call failed because there is none to give (`E_NOTIMPL`,
/// `TYPE_E_ELEMENTNOTFOUND`), which is an answer and not an error.
pub(crate) fn info_absent(e: &windows::core::Error) -> bool {
    e.code() == E_NOTIMPL || e.code() == TYPE_E_ELEMENTNOTFOUND
}

/// The object's type information (`IDispatch::GetTypeInfo(0)`); `None` when it offers none.
pub(crate) fn type_info(disp: &IDispatch) -> Result<Option<ITypeInfo>, AutomationError> {
    // SAFETY: `disp` is a live interface; the call only returns a count.
    let count = match unsafe { disp.GetTypeInfoCount() } {
        Ok(count) => count,
        Err(e) if info_absent(&e) => return Ok(None),
        Err(e) => return Err(type_info_error(e)),
    };
    if count == 0 {
        return Ok(None);
    }
    // SAFETY: index 0 exists (the count is not 0); the returned interface is owned.
    match unsafe { disp.GetTypeInfo(0, LOCALE_USER_DEFAULT) } {
        Ok(info) => Ok(Some(info)),
        Err(e) if info_absent(&e) => Ok(None),
        Err(e) => Err(type_info_error(e)),
    }
}

/// A name read from type information, refused as [`AutomationError::TooLarge`] past
/// [`MAX_INFO_UNITS`]; `None` when it is empty. `what` names it in that error.
pub(crate) fn info_text(
    name: &BSTR,
    what: &'static str,
) -> Result<Option<String>, AutomationError> {
    let units: &[u16] = name;
    if units.len() > MAX_INFO_UNITS {
        return Err(AutomationError::TooLarge {
            what,
            size: u64::try_from(units.len()).unwrap_or(u64::MAX),
            limit: u64::try_from(MAX_INFO_UNITS).unwrap_or(u64::MAX),
        });
    }
    let text = String::from_utf16_lossy(units);
    Ok((!text.is_empty()).then_some(text))
}

/// The name of the type `info` describes (`GetDocumentation(MEMBERID_NIL)`); `None` when empty.
pub(crate) fn info_name(info: &ITypeInfo) -> Result<Option<String>, AutomationError> {
    let mut name = BSTR::new();
    // SAFETY: `name` is a live local the call fills with a BSTR it then owns; the other outputs
    // are not asked for.
    unsafe {
        info.GetDocumentation(MEMBERID_NIL, Some(&raw mut name), None, std::ptr::null_mut(), None)
    }
    .map_err(type_info_error)?;
    info_text(&name, "a type name, in UTF-16 units")
}

/// The name of the object's type from its type information; `None` when it offers none.
pub(crate) fn type_name(disp: &IDispatch) -> Result<Option<String>, AutomationError> {
    match type_info(disp)? {
        Some(info) => info_name(&info),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_validated() {
        for good in ["Count", "Item", "_NewEnum", "a1", "X_y_2"] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
        let long = "a".repeat(MAX_NAME_LEN + 1);
        for bad in ["", "1abc", "a b", "a.b", "a-b", "Ä", "a(", "a\0", long.as_str()] {
            assert!(
                matches!(validate_name(bad), Err(AutomationError::InvalidName { .. })),
                "{bad:?}"
            );
        }
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN)).is_ok());
    }

    #[test]
    fn hresults_map_to_typed_errors() {
        let map = |hr: HRESULT| map_hresult(hr.into(), "M", Access::Call, 2, Some(1), "x");
        assert!(matches!(
            map(DISP_E_UNKNOWNNAME),
            AutomationError::MemberNotFound { access: Access::Call, .. }
        ));
        assert!(matches!(map(DISP_E_MEMBERNOTFOUND), AutomationError::MemberNotFound { .. }));
        assert!(matches!(
            map(DISP_E_BADPARAMCOUNT),
            AutomationError::BadArgumentCount { given: 2, .. }
        ));
        assert!(matches!(map(DISP_E_PARAMNOTOPTIONAL), AutomationError::BadArgumentCount { .. }));
        assert!(matches!(
            map(DISP_E_TYPEMISMATCH),
            AutomationError::TypeMismatch { argument: Some(1), .. }
        ));
        assert!(matches!(
            map(DISP_E_OVERFLOW),
            AutomationError::TypeMismatch { argument: None, .. }
        ));
        assert!(matches!(
            map(DISP_E_PARAMNOTFOUND),
            AutomationError::ParameterNotFound { argument: Some(1), .. }
        ));
        for hr in DISCONNECT_HRESULTS {
            assert!(matches!(map(hr), AutomationError::Disconnected { .. }), "{hr:?}");
        }
        assert!(matches!(map(windows::Win32::Foundation::E_FAIL), AutomationError::Com { .. }));
        // The server refusing as busy: a filter that gave up, or none that retried.
        for hr in [RPC_E_CALL_REJECTED, RPC_E_SERVERCALL_RETRYLATER] {
            assert!(
                matches!(map(hr), AutomationError::ServerBusy { ref member, hresult, .. } if member == "M" && hresult == hr.0),
                "{hr:?}"
            );
        }
        // Every mapped kind keeps the HRESULT it came from.
        for hr in [
            DISP_E_UNKNOWNNAME,
            DISP_E_MEMBERNOTFOUND,
            DISP_E_BADPARAMCOUNT,
            DISP_E_PARAMNOTOPTIONAL,
            DISP_E_TYPEMISMATCH,
            DISP_E_OVERFLOW,
            DISP_E_BADVARTYPE,
            DISP_E_PARAMNOTFOUND,
            RPC_E_DISCONNECTED,
            windows::Win32::Foundation::E_FAIL,
        ] {
            assert_eq!(map(hr).hresult(), Some(hr.0), "{hr:?}");
        }
    }

    #[test]
    fn gone_candidates_are_a_handle_e_nointerface_and_a_server_gone_exception() {
        let map = |hr: HRESULT| map_hresult(hr.into(), "M", Access::Get, 0, None, "x");
        let exception = |scode: HRESULT| AutomationError::Exception {
            member: "M".to_owned(),
            source: None,
            description: None,
            code: 0,
            scode: scode.0,
        };
        assert_eq!(gone_candidate(&map(E_NOINTERFACE), true), Some(E_NOINTERFACE.0));
        assert_eq!(gone_candidate(&map(E_NOINTERFACE), false), None, "never on the root");
        assert_eq!(gone_candidate(&map(windows::Win32::Foundation::E_FAIL), true), None);
        // A server-gone `HRESULT` of the call itself is a disconnect already, not a candidate.
        assert_eq!(gone_candidate(&map(RPC_E_DISCONNECTED), true), None);
        assert_eq!(gone_candidate(&exception(E_NOINTERFACE), true), None);
        for hr in DISCONNECT_HRESULTS {
            for on_handle in [true, false] {
                assert_eq!(gone_candidate(&exception(hr), on_handle), Some(hr.0), "{hr:?}");
            }
        }
        assert_eq!(gone_candidate(&exception(RPC_E_CALL_REJECTED), false), None);
    }
}
