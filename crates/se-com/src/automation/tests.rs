// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the automation backend without Solid Edge.
//!
//! They drive objects through the same worker, invoke path, value conversion, handle table and
//! error mapping that Solid Edge gets:
//!
//! - `Scripting.Dictionary` and `Scripting.FileSystemObject` (the Microsoft Scripting Runtime,
//!   `scrrun.dll`), created in-process with `CoCreateInstance`. Assumption: every Windows
//!   installation, including GitHub's `windows-latest` runner images, registers them; they ship
//!   with Windows Script Host. This file is the only place the crate creates an object.
//! - `Probe`, a test double implemented here, for what those objects cannot show: object results,
//!   a call that blocks until the test lets it go, a server that disconnects, a deferred
//!   `EXCEPINFO`, odd result types, and reference counts (a probe counts its own drops, which
//!   proves exactly when the worker released it).
//! - A busy server: a `Scripting.Dictionary` on another session's worker whose message filter is
//!   swapped for `Rejector`, which refuses incoming calls as the test says, reached from a second
//!   session through a proxy, so the worker's own filter really gets `RetryRejectedCall`.
//! - Windows the tests create themselves (`window::testing`), for the dialog probe.

use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CO_E_OBJNOTCONNECTED, DISP_E_BADPARAMCOUNT, DISP_E_EXCEPTION, DISP_E_MEMBERNOTFOUND,
    DISP_E_TYPEMISMATCH, DISP_E_UNKNOWNNAME, E_FAIL, E_NOINTERFACE, E_NOTIMPL, RPC_E_CALL_REJECTED,
    RPC_E_DISCONNECTED, RPC_E_SERVERCALL_RETRYLATER,
};
use windows::Win32::Media::Audio::{IMessageFilter, IMessageFilter_Impl};
use windows::Win32::Media::HTASK;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSIDFromProgID, CoCreateInstance, CoDisconnectObject, DISPATCH_FLAGS,
    DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl,
    IGlobalInterfaceTable, INTERFACEINFO, ITypeInfo, PENDINGMSG_WAITDEFPROCESS, SAFEARRAYBOUND,
    SERVERCALL_ISHANDLED, SERVERCALL_REJECTED, SERVERCALL_RETRYLATER,
};
use windows::Win32::System::Ole::{SafeArrayCreate, SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VT_ARRAY, VT_BSTR, VT_BYREF, VT_DISPATCH, VT_I4, VT_R8, VT_RECORD, VT_UI8,
    VT_UNKNOWN, VT_VARIANT, VariantCopy,
};
use windows::core::{BSTR, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, implement};

use super::filter::{self, CallScope, FilterRegistration};
use super::invoke;
use super::variant::{self, Budget, OwnedVariant, Raw, header_mut};
use super::window::testing::{TestWindow, pump};
use super::*;
use crate::typelib::com::ComApartment;

// ---------------------------------------------------------------------------------------------
// Helpers

/// Creates an in-process object by ProgID. Test-only: the library itself never creates objects.
fn create(prog_id: &str) -> Result<IDispatch, AutomationError> {
    let name = HSTRING::from(prog_id);
    // SAFETY: `name` is a live NUL-terminated wide string; the call only reads the registry.
    let clsid = unsafe { CLSIDFromProgID(&name) }
        .map_err(|source| AutomationError::UnknownProgId { prog_id: prog_id.to_owned(), source })?;
    // SAFETY: `clsid` is a live local; the returned interface is owned. In-process servers only.
    unsafe { CoCreateInstance(&raw const clsid, None, CLSCTX_INPROC_SERVER) }
        .map_err(|source| AutomationError::AttachFailed { prog_id: prog_id.to_owned(), source })
}

fn options() -> SessionOptions {
    SessionOptions::default().with_call_timeout(Duration::from_secs(30))
}

fn dictionary() -> Session {
    Session::start(|| create("Scripting.Dictionary"), options()).unwrap()
}

fn s(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// Polls `f` until it returns `Some`, for at most `bound`.
fn eventually<T>(bound: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = f() {
            return value;
        }
        assert!(start.elapsed() < bound, "condition not reached within {bound:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------------------------------------
// The test double

#[derive(Default)]
struct Counters {
    created: AtomicUsize,
    dropped: AtomicUsize,
    connects: AtomicUsize,
    id_calls: AtomicUsize,
    next_id: AtomicI64,
    /// How many times a root probe answered `GetTypeInfoCount`: the worker's root probe.
    root_probes: AtomicUsize,
    /// The whole server is gone (`Disconnect` sets it, the next connect clears it): every probe
    /// fails `GetTypeInfoCount` with `RPC_E_DISCONNECTED`.
    server_gone: AtomicBool,
    /// When not 0, the `HRESULT` a root probe's `GetTypeInfoCount` fails with.
    root_answer: AtomicI32,
    /// When set, the children's `GetTypeInfoCount` fails with `RPC_E_DISCONNECTED`.
    children_gone: AtomicBool,
    /// How many times a child answered `GetTypeInfoCount`: the worker's probe of a handle.
    child_probes: AtomicUsize,
    /// When not 0, the `HRESULT` a child's `GetTypeInfoCount` fails with.
    child_answer: AtomicI32,
    /// When not 0, the `HRESULT` `Vanish` fails with; `RPC_E_DISCONNECTED` otherwise.
    vanish_code: AtomicI32,
}

impl Counters {
    fn live(&self) -> usize {
        self.created
            .load(Ordering::SeqCst)
            .checked_sub(self.dropped.load(Ordering::SeqCst))
            .unwrap()
    }
}

/// The test's side of a blocking call: `entered` fires when the call starts, and the call returns
/// once the test sends on `release` (or after 30 s, so a failed test cannot hang the run).
struct Gate {
    entered: Mutex<SyncSender<()>>,
    release: Mutex<Receiver<()>>,
}

fn gate() -> (Arc<Gate>, Receiver<()>, SyncSender<()>) {
    let (entered_tx, entered_rx) = mpsc::sync_channel(16);
    let (release_tx, release_rx) = mpsc::sync_channel(16);
    let gate = Gate { entered: Mutex::new(entered_tx), release: Mutex::new(release_rx) };
    (Arc::new(gate), entered_rx, release_tx)
}

const MEMBERS: [(&str, i32); 16] = [
    ("Id", 1),
    ("Child", 2),
    ("Block", 3),
    ("Disconnect", 4),
    ("Echo", 5),
    ("Children", 6),
    ("Weird", 7),
    ("Fail", 8),
    ("ThirdArgBad", 9),
    ("Tick", 10),
    ("SlowChildren", 11),
    ("Hook", 12),
    ("MismatchNoArg", 13),
    ("hWnd", 14),
    ("Vanish", 15),
    ("NoInterface", 16),
];

/// What the `Hook` member returns: a result a test builds on the worker thread.
type Hook = Arc<dyn Fn() -> VARIANT + Send + Sync>;

static WEIRD_TARGET: i32 = 7;

#[implement(IDispatch)]
struct Probe {
    id: i64,
    counters: Arc<Counters>,
    gate: Option<Arc<Gate>>,
    /// When set, the final `Release` blocks on this gate before the probe goes.
    slow_release: Option<Arc<Gate>>,
    hook: Option<Hook>,
    /// What `hWnd` returns; without it the member is not found.
    hwnd: Option<isize>,
    /// Made by the session's connector: the root object.
    root: bool,
}

impl Probe {
    fn dispatch(counters: &Arc<Counters>, gate: Option<Arc<Gate>>) -> IDispatch {
        Self::build(counters, gate, None, None, None)
    }

    fn build(
        counters: &Arc<Counters>,
        gate: Option<Arc<Gate>>,
        slow_release: Option<Arc<Gate>>,
        hook: Option<Hook>,
        hwnd: Option<isize>,
    ) -> IDispatch {
        counters.created.fetch_add(1, Ordering::SeqCst);
        let id = counters.next_id.fetch_add(1, Ordering::SeqCst);
        let counters = Arc::clone(counters);
        Probe { id, counters, gate, slow_release, hook, hwnd, root: false }.into()
    }

    /// A root object, as the session's connector makes it.
    fn root(
        counters: &Arc<Counters>,
        gate: Option<Arc<Gate>>,
        hook: Option<Hook>,
        hwnd: Option<isize>,
    ) -> IDispatch {
        counters.created.fetch_add(1, Ordering::SeqCst);
        let id = counters.next_id.fetch_add(1, Ordering::SeqCst);
        let counters = Arc::clone(counters);
        Probe { id, counters, gate, slow_release: None, hook, hwnd, root: true }.into()
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        if let Some(gate) = &self.slow_release {
            let _ = gate.entered.lock().unwrap().send(());
            let _ = gate.release.lock().unwrap().recv_timeout(Duration::from_secs(30));
        }
        self.counters.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

fn object_variant(disp: IDispatch) -> VARIANT {
    let mut v = VARIANT::default();
    let header = header_mut(&mut v);
    header.vt = VT_DISPATCH;
    header.Anonymous.pdispVal = ManuallyDrop::new(Some(disp));
    v
}

fn plain_variant(value: &Value) -> VARIANT {
    let fail = |_| Err(AutomationError::WorkerGone);
    variant::to_variant(value, &mut Budget::new(), &fail, "probe").unwrap().into_raw()
}

unsafe extern "system" fn deferred_fill(info: *mut EXCEPINFO) -> HRESULT {
    // SAFETY: COM passes the structure the probe handed out; the caller owns and frees the BSTRs.
    unsafe {
        (*info).bstrDescription = ManuallyDrop::new(BSTR::from("deferred description"));
        (*info).scode = E_FAIL.0;
    }
    HRESULT(0)
}

impl IDispatch_Impl for Probe_Impl {
    fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
        let counters = &self.counters;
        if self.root {
            counters.root_probes.fetch_add(1, Ordering::SeqCst);
        } else {
            counters.child_probes.fetch_add(1, Ordering::SeqCst);
        }
        if counters.server_gone.load(Ordering::SeqCst) {
            return Err(RPC_E_DISCONNECTED.into());
        }
        let answer = counters.root_answer.load(Ordering::SeqCst);
        if self.root && answer != 0 {
            return Err(HRESULT(answer).into());
        }
        if !self.root && counters.children_gone.load(Ordering::SeqCst) {
            return Err(RPC_E_DISCONNECTED.into());
        }
        let answer = counters.child_answer.load(Ordering::SeqCst);
        if !self.root && answer != 0 {
            return Err(HRESULT(answer).into());
        }
        Ok(0)
    }

    fn GetTypeInfo(&self, _: u32, _: u32) -> windows::core::Result<ITypeInfo> {
        Err(E_NOTIMPL.into())
    }

    fn GetIDsOfNames(
        &self,
        _: *const GUID,
        names: *const PCWSTR,
        count: u32,
        _: u32,
        ids: *mut i32,
    ) -> windows::core::Result<()> {
        assert_eq!(count, 1);
        // SAFETY: the caller passes one valid name and room for one id.
        let name = unsafe { (*names).to_string() }.unwrap();
        let id = MEMBERS.iter().find(|(n, _)| *n == name).map(|(_, id)| *id);
        let id = id.ok_or(windows::core::Error::from(DISP_E_UNKNOWNNAME))?;
        // SAFETY: as above.
        unsafe { *ids = id };
        Ok(())
    }

    fn Invoke(
        &self,
        id: i32,
        _: *const GUID,
        _: u32,
        flags: DISPATCH_FLAGS,
        params: *const DISPPARAMS,
        result: *mut VARIANT,
        excep: *mut EXCEPINFO,
        arg_err: *mut u32,
    ) -> windows::core::Result<()> {
        // SAFETY: the caller passes valid parameters for the whole call.
        let params = unsafe { &*params };
        let set = |v: VARIANT| {
            assert!(!result.is_null(), "a result was expected");
            // SAFETY: the caller's result slot is `VT_EMPTY` and takes ownership of `v`.
            unsafe { result.write(v) };
        };
        let want_get = flags == DISPATCH_PROPERTYGET;
        match id {
            1 if want_get => {
                self.counters.id_calls.fetch_add(1, Ordering::SeqCst);
                set(plain_variant(&Value::Int(self.id)));
            }
            // Children carry the parent's hook, so a conversion can fail on a handle target.
            2 if want_get => set(object_variant(Probe::build(
                &self.counters,
                None,
                None,
                self.hook.clone(),
                None,
            ))),
            3 => {
                let gate = self.gate.as_ref().unwrap();
                gate.entered.lock().unwrap().send(()).unwrap();
                let _ = gate.release.lock().unwrap().recv_timeout(Duration::from_secs(30));
                set(object_variant(Probe::dispatch(&self.counters, None)));
            }
            // The whole server goes: the root probe fails too, until the next connect.
            4 => {
                self.counters.server_gone.store(true, Ordering::SeqCst);
                return Err(RPC_E_DISCONNECTED.into());
            }
            5 if flags == DISPATCH_METHOD => {
                if params.cArgs == 0 {
                    return Err(DISP_E_BADPARAMCOUNT.into());
                }
                let mut out = VARIANT::default();
                // SAFETY: `rgvarg` holds `cArgs` variants, the caller's first argument last.
                unsafe {
                    let first = params.rgvarg.add(params.cArgs as usize).sub(1);
                    VariantCopy(&raw mut out, first)?;
                }
                set(out);
            }
            6 if want_get => {
                // SAFETY: a new vector of three `IDispatch` slots; `SafeArrayPutElement` AddRefs
                // each child, and the variant handed back owns the array.
                unsafe {
                    let psa = SafeArrayCreateVector(VT_DISPATCH, 0, 3);
                    for i in 0..3i32 {
                        let child = Probe::dispatch(&self.counters, None);
                        SafeArrayPutElement(psa, &raw const i, child.as_raw())?;
                    }
                    let mut v = VARIANT::default();
                    let header = header_mut(&mut v);
                    header.vt = VARENUM(VT_ARRAY.0 | VT_DISPATCH.0);
                    header.Anonymous.parray = psa;
                    set(v);
                }
            }
            7 if want_get => {
                let mut v = VARIANT::default();
                let header = header_mut(&mut v);
                header.vt = VARENUM(VT_BYREF.0 | VT_I4.0);
                header.Anonymous.plVal = (&raw const WEIRD_TARGET).cast_mut();
                set(v);
            }
            8 => {
                // SAFETY: the caller passes a zeroed `EXCEPINFO` it frees.
                unsafe {
                    (*excep).bstrSource = ManuallyDrop::new(BSTR::from("Probe"));
                    (*excep).pfnDeferredFillIn = Some(deferred_fill);
                }
                return Err(DISP_E_EXCEPTION.into());
            }
            9 => {
                // Names `rgvarg[0]`, which is the caller's last argument.
                // SAFETY: the caller passes a live `u32`.
                unsafe { *arg_err = 0 };
                return Err(DISP_E_TYPEMISMATCH.into());
            }
            10 if flags == DISPATCH_METHOD => {}
            11 if want_get => {
                // Three children whose last `Release` blocks on this probe's gate.
                // SAFETY: as for `Children`.
                unsafe {
                    let psa = SafeArrayCreateVector(VT_DISPATCH, 0, 3);
                    for i in 0..3i32 {
                        let child =
                            Probe::build(&self.counters, None, self.gate.clone(), None, None);
                        SafeArrayPutElement(psa, &raw const i, child.as_raw())?;
                    }
                    let mut v = VARIANT::default();
                    let header = header_mut(&mut v);
                    header.vt = VARENUM(VT_ARRAY.0 | VT_DISPATCH.0);
                    header.Anonymous.parray = psa;
                    set(v);
                }
            }
            12 => set((self.hook.as_ref().unwrap())()),
            // A type mismatch that names no argument: `puArgErr` is left alone.
            13 => return Err(DISP_E_TYPEMISMATCH.into()),
            14 if want_get => match self.hwnd {
                Some(hwnd) => set(plain_variant(&Value::Int(hwnd as i64))),
                None => return Err(DISP_E_MEMBERNOTFOUND.into()),
            },
            // Only this object goes; the server (and its root) stays.
            // What a dead proxy can answer, and a live object too.
            16 => return Err(E_NOINTERFACE.into()),
            15 => {
                let code = self.counters.vanish_code.load(Ordering::SeqCst);
                let code = if code == 0 { RPC_E_DISCONNECTED } else { HRESULT(code) };
                return Err(code.into());
            }
            _ => return Err(DISP_E_MEMBERNOTFOUND.into()),
        }
        Ok(())
    }
}

/// A session whose root is a fresh probe on every attach.
fn probe_session(
    counters: &Arc<Counters>,
    gate: Option<Arc<Gate>>,
    options: SessionOptions,
) -> Session {
    probe_session_with(counters, gate, None, options)
}

/// As [`probe_session`], with a `Hook` member.
fn probe_session_with(
    counters: &Arc<Counters>,
    gate: Option<Arc<Gate>>,
    hook: Option<Hook>,
    options: SessionOptions,
) -> Session {
    probe_session_full(counters, gate, hook, None, options)
}

/// As [`probe_session`], with a `Hook` member and an `hWnd` property.
fn probe_session_full(
    counters: &Arc<Counters>,
    gate: Option<Arc<Gate>>,
    hook: Option<Hook>,
    hwnd: Option<isize>,
    options: SessionOptions,
) -> Session {
    let counters = Arc::clone(counters);
    Session::start(
        move || {
            counters.connects.fetch_add(1, Ordering::SeqCst);
            counters.server_gone.store(false, Ordering::SeqCst);
            Ok(Probe::root(&counters, gate.clone(), hook.clone(), hwnd))
        },
        options,
    )
    .unwrap()
}

fn handle(value: Value) -> Handle {
    value.as_handle().unwrap_or_else(|| panic!("not an object: {value:?}"))
}

// ---------------------------------------------------------------------------------------------
// Scripting.Dictionary and FileSystemObject

#[test]
fn dictionary_round_trips_every_value_type() {
    let dict = dictionary();
    let values = [
        Value::Empty,
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        Value::Int(0),
        Value::Int(-5),
        Value::Int(i64::from(i32::MAX)),
        Value::Int(i64::from(i32::MIN)),
        Value::Int(1 << 40),
        Value::Int(i64::MIN),
        Value::Float(1.5),
        Value::Float(-1e300),
        s(""),
        s("plain"),
        s("ünïcödé ✓ 😀"),
        Value::Date(OleDate(45_000.5)),
        Value::Currency(Currency(-123_456)),
        Value::Decimal(Decimal { negative: true, scale: 4, mantissa: (1 << 90) + 17 }),
        Value::Error(MISSING_SCODE),
        Value::Error(E_FAIL.0),
        Value::Array(vec![]),
        Value::Array(vec![
            Value::Int(1),
            s("a"),
            Value::Bool(true),
            Value::Null,
            Value::Float(2.5),
        ]),
    ];
    for (index, value) in values.iter().enumerate() {
        let key = Value::Int(i64::try_from(index).unwrap());
        dict.call(Target::Root, "Add", &[key.clone(), value.clone()]).unwrap();
        let back = dict.get(Target::Root, "Item", &[key]).unwrap();
        assert_eq!(&back, value, "value {index}");
    }
    let count = dict.get(Target::Root, "Count", &[]).unwrap();
    assert_eq!(count, Value::Int(i64::try_from(values.len()).unwrap()));
}

#[test]
fn dictionary_put_get_exists_keys_remove() {
    let dict = dictionary();
    dict.call(Target::Root, "Add", &[s("k1"), s("v1")]).unwrap();
    dict.call(Target::Root, "Add", &[s("k2"), Value::Int(2)]).unwrap();
    // Argument order: Add(key, item), so the item comes back under the key, not the other way.
    assert_eq!(dict.get(Target::Root, "Item", &[s("k1")]).unwrap(), s("v1"));
    assert_eq!(dict.call(Target::Root, "Exists", &[s("k1")]).unwrap(), Value::Bool(true));
    assert_eq!(dict.call(Target::Root, "Exists", &[s("v1")]).unwrap(), Value::Bool(false));
    // Indexed put: Item(key) = value.
    dict.put(Target::Root, "Item", &[s("k1")], Value::Float(9.25)).unwrap();
    assert_eq!(dict.get(Target::Root, "Item", &[s("k1")]).unwrap(), Value::Float(9.25));
    // Keys() returns a SAFEARRAY of VARIANT.
    assert_eq!(dict.call(Target::Root, "Keys", &[]).unwrap(), Value::Array(vec![s("k1"), s("k2")]));
    assert_eq!(
        dict.call(Target::Root, "Items", &[]).unwrap(),
        Value::Array(vec![Value::Float(9.25), Value::Int(2)])
    );
    assert_eq!(dict.call(Target::Root, "Remove", &[s("k1")]).unwrap(), Value::Empty);
    assert_eq!(dict.get(Target::Root, "Count", &[]).unwrap(), Value::Int(1));
}

#[test]
fn dictionary_errors_are_typed() {
    let dict = dictionary();
    let err = dict.get(Target::Root, "NoSuchMember", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::MemberNotFound { member, access: Access::Get, .. } if member == "NoSuchMember"),
        "{err:?}"
    );
    // Count is read-only. Observed: the scripting runtime answers a put on it with
    // DISP_E_BADPARAMCOUNT, not DISP_E_MEMBERNOTFOUND; the error reports what the server said.
    let err = dict.put(Target::Root, "Count", &[], Value::Int(3)).unwrap_err();
    // `given` counts what was sent: the value of the put.
    assert!(
        matches!(err, AutomationError::BadArgumentCount { given: 1, hresult, .. } if hresult == DISP_E_BADPARAMCOUNT.0),
        "{err:?}"
    );
    let err = dict.call(Target::Root, "Add", &[s("only a key")]).unwrap_err();
    assert!(matches!(err, AutomationError::BadArgumentCount { given: 1, .. }), "{err:?}");
    let err = dict.call(Target::Root, "Exists", &[s("a"), s("b"), s("c")]).unwrap_err();
    assert!(matches!(err, AutomationError::BadArgumentCount { given: 3, .. }), "{err:?}");
    // Adding a key twice raises the server's exception (DISP_E_EXCEPTION with an EXCEPINFO).
    dict.call(Target::Root, "Add", &[s("dup"), Value::Int(1)]).unwrap();
    let err = dict.call(Target::Root, "Add", &[s("dup"), Value::Int(2)]).unwrap_err();
    match &err {
        AutomationError::Exception { member, source, description, code, scode } => {
            assert_eq!(member, "Add");
            // Visual Basic run-time error 457, "key already associated with an element".
            // Observed: the scripting runtime fills only `scode`, no source or description
            // (script hosts look the text up themselves); the probe test covers the strings.
            assert_eq!(*scode, 0x800A_01C9_u32 as i32);
            assert_eq!((source, description, *code), (&None, &None, 0));
        }
        other => panic!("expected an exception, got {other:?}"),
    }
    assert_eq!(err.hresult(), Some(0x800A_01C9_u32 as i32));
    // Removing a missing key: run-time error 32811, "element not found".
    let err = dict.call(Target::Root, "Remove", &[s("missing")]).unwrap_err();
    assert!(
        matches!(err, AutomationError::Exception { scode, .. } if scode == 0x800A_802B_u32 as i32),
        "{err:?}"
    );
    // The worker is fine afterwards.
    assert_eq!(dict.get(Target::Root, "Count", &[]).unwrap(), Value::Int(1));
}

#[test]
fn file_system_object_type_mismatch_names_the_argument() {
    let fso = Session::start(|| create("Scripting.FileSystemObject"), options()).unwrap();
    // BuildPath(path As String, name As String): a string-only operation, reads nothing.
    assert_eq!(fso.call(Target::Root, "BuildPath", &[s("a"), s("b")]).unwrap(), s("a\\b"));
    let err = fso
        .call(Target::Root, "BuildPath", &[s("a"), Value::Array(vec![Value::Int(1)])])
        .unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: Some(1), .. }), "{err:?}");
    let err = fso.call(Target::Root, "BuildPath", &[Value::Array(vec![]), s("b")]).unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: Some(0), .. }), "{err:?}");
}

#[test]
fn file_system_object_hands_out_handles_to_handles() {
    let fso = Session::start(|| create("Scripting.FileSystemObject"), options()).unwrap();
    let drives = handle(fso.get(Target::Root, "Drives", &[]).unwrap());
    let count = fso.get(drives.into(), "Count", &[]).unwrap();
    assert!(matches!(count, Value::Int(n) if n >= 1), "{count:?}");
    // The scripting runtime describes its objects: the type name comes from ITypeInfo.
    let name = fso.type_name(drives.into()).unwrap().unwrap();
    assert!(!name.is_empty() && name.len() < 256, "{name}");
    assert_eq!(fso.type_name(Target::Root).unwrap().as_deref(), Some("IFileSystem3"));
    assert_eq!(fso.status().unwrap().live_handles, 1);
    fso.release(drives).unwrap();
    assert!(matches!(
        fso.get(drives.into(), "Count", &[]),
        Err(AutomationError::StaleHandle { .. })
    ));
    assert_eq!(fso.status().unwrap().live_handles, 0);
}

#[test]
fn names_and_argument_counts_are_checked_before_any_com_call() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    for bad in ["", "a b", "Id()", "Child.Id", "1x", "Id\0"] {
        let err = session.get(Target::Root, bad, &[]).unwrap_err();
        assert!(matches!(err, AutomationError::InvalidName { .. }), "{bad:?}: {err:?}");
    }
    let many = vec![Value::Int(0); MAX_ARGUMENTS + 1];
    let err = session.call(Target::Root, "Echo", &many).unwrap_err();
    assert!(matches!(err, AutomationError::TooManyArguments { given: 33, limit: 32 }), "{err:?}");
    let err = session
        .put(Target::Root, "Id", &vec![Value::Int(0); MAX_ARGUMENTS], Value::Int(1))
        .unwrap_err();
    assert!(matches!(err, AutomationError::TooManyArguments { .. }), "{err:?}");
    // Nothing reached the server: it was never even attached.
    assert_eq!(counters.connects.load(Ordering::SeqCst), 0);
    // Exactly MAX_ARGUMENTS is fine.
    let ok = session.call(Target::Root, "Echo", &vec![Value::Int(4); MAX_ARGUMENTS]).unwrap();
    assert_eq!(ok, Value::Int(4));
}

// ---------------------------------------------------------------------------------------------
// The probe: objects, odd types, exceptions

#[test]
fn objects_round_trip_as_handles() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let id = session.get(child.into(), "Id", &[]).unwrap();
    // The object goes back to the server as an argument and comes back under a new handle.
    let echoed = session.call(Target::Root, "Echo", &[Value::Object(child), Value::Int(9)]);
    let echoed = handle(echoed.unwrap());
    assert_ne!(echoed, child);
    assert_eq!(session.get(echoed.into(), "Id", &[]).unwrap(), id);
    // Arguments go in the caller's order: Echo returns the first one.
    let first = session.call(Target::Root, "Echo", &[Value::Int(1), Value::Int(2), Value::Int(3)]);
    assert_eq!(first.unwrap(), Value::Int(1));
    // Nothing (a null object) both ways.
    assert_eq!(session.call(Target::Root, "Echo", &[Value::Nothing]).unwrap(), Value::Nothing);
    // A put of an object is refused before the worker sees it.
    let err = session.put(Target::Root, "Id", &[], Value::Object(child)).unwrap_err();
    assert!(matches!(err, AutomationError::ObjectPutRefused { .. }), "{err:?}");
    let err =
        session.put(Target::Root, "Id", &[], Value::Array(vec![Value::Object(child)])).unwrap_err();
    assert!(matches!(err, AutomationError::ObjectPutRefused { .. }), "{err:?}");
    // A method with no result.
    assert_eq!(session.call(Target::Root, "Tick", &[]).unwrap(), Value::Empty);
    // A put on a property that only reads, and a get of a method: DISP_E_MEMBERNOTFOUND.
    let err = session.put(Target::Root, "Id", &[], Value::Int(1)).unwrap_err();
    assert!(matches!(err, AutomationError::MemberNotFound { access: Access::Put, .. }), "{err:?}");
    let err = session.get(Target::Root, "Tick", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::MemberNotFound { access: Access::Get, .. }), "{err:?}");
    // The probe has no type information.
    assert_eq!(session.type_name(child.into()).unwrap(), None);
    // An array of objects (SAFEARRAY of VT_DISPATCH) becomes an array of handles.
    let children = session.get(Target::Root, "Children", &[]).unwrap();
    let Value::Array(items) = children else { panic!("{children:?}") };
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|v| v.as_handle().is_some()));
    assert_eq!(session.status().unwrap().live_handles, 5);
}

#[test]
fn unsupported_result_types_are_typed_errors() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let err = session.get(Target::Root, "Weird", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::UnsupportedType { vartype: 0x4003, .. }), "{err:?}");
    // The worker carries on.
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
}

#[test]
fn exceptions_run_the_deferred_fill_in() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let err = session.call(Target::Root, "Fail", &[]).unwrap_err();
    match err {
        AutomationError::Exception { member, source, description, code, scode } => {
            assert_eq!(member, "Fail");
            assert_eq!(source.as_deref(), Some("Probe"));
            assert_eq!(description.as_deref(), Some("deferred description"));
            assert_eq!((code, scode), (0, E_FAIL.0));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn type_mismatch_position_counts_in_caller_order() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    // The probe names rgvarg[0], which is the caller's last argument.
    let args = [Value::Int(0), Value::Int(1), Value::Int(2)];
    let err = session.call(Target::Root, "ThirdArgBad", &args).unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: Some(2), .. }), "{err:?}");
    // For a put, rgvarg[0] is the value, reported as the position after the last argument.
    let err =
        session.put(Target::Root, "ThirdArgBad", &[Value::Int(0)], Value::Int(1)).unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: Some(1), .. }), "{err:?}");
}

// ---------------------------------------------------------------------------------------------
// Handle lifecycle, proved with the probes' own drop counts

#[test]
fn release_drops_the_object_and_stales_the_handle() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(counters.live(), 3);
    session.release(a).unwrap();
    assert_eq!(counters.live(), 2);
    assert!(matches!(
        session.get(a.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { handle }) if handle == a
    ));
    assert!(matches!(session.release(a), Err(AutomationError::StaleHandle { .. })));
    // A new handle in a's slot is not a.
    let c = handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_ne!(c, a);
    assert!(session.get(a.into(), "Id", &[]).is_err());
    assert_eq!(session.release_all().unwrap(), 2);
    assert_eq!(counters.live(), 1, "only the root is left");
    assert!(session.get(b.into(), "Id", &[]).is_err());
    assert!(session.get(c.into(), "Id", &[]).is_err());
}

#[test]
fn full_table_refuses_without_leaking() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options().with_max_handles(2));
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    // Three objects in one result, room for one more: all or nothing.
    let err = session.get(Target::Root, "Children", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::HandleTableFull { limit: 2 }), "{err:?}");
    assert_eq!(session.status().unwrap().live_handles, 1);
    assert_eq!(counters.live(), 2, "root and a; the three children were released");
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(Target::Root, "Child", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::HandleTableFull { .. }), "{err:?}");
    assert_eq!(counters.live(), 3);
    session.release(a).unwrap();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
}

#[test]
fn handles_of_another_session_are_stale() {
    let counters = Arc::new(Counters::default());
    let one = probe_session(&counters, None, options());
    let two = probe_session(&counters, None, options());
    let a = handle(one.get(Target::Root, "Child", &[]).unwrap());
    handle(two.get(Target::Root, "Child", &[]).unwrap());
    assert!(matches!(two.get(a.into(), "Id", &[]), Err(AutomationError::StaleHandle { .. })));
    assert!(matches!(two.release(a), Err(AutomationError::StaleHandle { .. })));
}

#[test]
fn disconnect_drops_every_handle_and_reattaches() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let root_id = session.get(Target::Root, "Id", &[]).unwrap();
    assert_eq!(counters.live(), 2);
    let err = session.call(child.into(), "Disconnect", &[]).unwrap_err();
    assert!(
        matches!(err, AutomationError::Disconnected { hresult, .. } if hresult == RPC_E_DISCONNECTED.0),
        "{err:?}"
    );
    // Every object of the dead connection is released, the root included.
    assert_eq!(counters.live(), 0);
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
    assert!(matches!(
        session.get(child.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { .. })
    ));
    assert_eq!(counters.connects.load(Ordering::SeqCst), 1);
    // The next request on the root attaches again, under a new epoch.
    let new_root_id = session.get(Target::Root, "Id", &[]).unwrap();
    assert_ne!(new_root_id, root_id);
    assert_eq!(counters.connects.load(Ordering::SeqCst), 2);
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_ne!(after.epoch, before.epoch);
    // A handle of the new connection reuses slot 0 but is not the old handle.
    let fresh = handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(fresh.slot, child.slot);
    assert_ne!(fresh, child);
    assert!(session.get(child.into(), "Id", &[]).is_err());
    assert!(session.get(fresh.into(), "Id", &[]).is_ok());
}

#[test]
fn shutdown_releases_everything_and_stops_the_worker() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let clone = session.clone();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    handle(clone.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(counters.live(), 3);
    drop(session);
    // One clone still holds the worker.
    assert_eq!(counters.live(), 3);
    assert!(clone.get(Target::Root, "Id", &[]).is_ok());
    drop(clone);
    // Dropping the last handle waited for the worker: every object is gone, and the connector
    // (which holds a reference to the counters) was dropped with the thread.
    assert_eq!(counters.live(), 0);
    assert_eq!(Arc::strong_count(&counters), 1);
}

// ---------------------------------------------------------------------------------------------
// Timeouts, busy, the queue, a dead worker, many callers

#[test]
fn a_stuck_call_times_out_then_makes_the_worker_busy() {
    let counters = Arc::new(Counters::default());
    let (gate, entered, release) = gate();
    let session = probe_session(&counters, Some(gate), options());
    session.attach().unwrap();
    let short = session.with_timeout(Duration::from_millis(200));
    let submitted = Instant::now();
    let caller = std::thread::spawn(move || short.call(Target::Root, "Block", &[]));
    entered.recv_timeout(Duration::from_secs(10)).expect("the call never started");
    let err = caller.join().unwrap().unwrap_err();
    assert!(
        matches!(&err, AutomationError::Timeout { member, .. } if member == "Block"),
        "{err:?}"
    );
    // The call is still running: requests fail at once, naming it.
    let started = Instant::now();
    let err = session.get(Target::Root, "Id", &[]).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5), "busy must fail fast");
    match err {
        AutomationError::Busy { member, running_for } => {
            assert_eq!(member, "Block");
            // Measured from when the worker started the call: after the submit, up to now.
            assert!(running_for > Duration::ZERO, "{running_for:?}");
            assert!(running_for <= submitted.elapsed(), "{running_for:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(session.status(), Err(AutomationError::Busy { .. })));
    // Let the server answer: its late result (a new object) is dropped, not added to the table.
    release.send(()).unwrap();
    let status = eventually(Duration::from_secs(10), || session.status().ok());
    assert_eq!(status.live_handles, 0);
    assert_eq!(counters.live(), 1, "only the root; the late child was released");
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
}

#[test]
fn a_queued_request_that_times_out_never_runs() {
    let counters = Arc::new(Counters::default());
    let (gate, entered, release) = gate();
    let session = probe_session(&counters, Some(gate), options().with_queue_capacity(1));
    session.attach().unwrap();
    let long = session.clone();
    let caller = std::thread::spawn(move || long.call(Target::Root, "Block", &[]));
    entered.recv_timeout(Duration::from_secs(10)).expect("the call never started");
    // The worker is occupied (not stuck): this request queues, then times out waiting.
    let short = session.with_timeout(Duration::from_millis(50));
    let err = short.get(Target::Root, "Id", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Timeout { .. }), "{err:?}");
    // It still sits in the queue (cancelled), which holds one request: the next one is refused.
    let err = session.get(Target::Root, "Id", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::QueueFull { capacity: 1 }), "{err:?}");
    release.send(()).unwrap();
    let late = caller.join().unwrap().unwrap();
    assert!(late.as_handle().is_some(), "the caller that waited gets its result");
    session.status().unwrap();
    assert_eq!(counters.id_calls.load(Ordering::SeqCst), 0, "the cancelled request never ran");
}

#[test]
fn a_dead_worker_is_a_typed_error_not_a_hang() {
    let dict = dictionary();
    let err = dict
        .submit("boom", |_, _| -> Result<(), AutomationError> { panic!("test: the worker dies") })
        .unwrap_err();
    assert!(matches!(err, AutomationError::WorkerGone), "{err:?}");
    let err = dict.get(Target::Root, "Count", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::WorkerGone), "{err:?}");
    drop(dict);
}

#[test]
fn many_threads_share_one_worker() {
    let dict = dictionary();
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let dict = dict.clone();
            std::thread::spawn(move || {
                for i in 0..50 {
                    let key = s(&format!("{t}-{i}"));
                    let item = Value::Int(t * 1000 + i);
                    dict.call(Target::Root, "Add", &[key.clone(), item.clone()]).unwrap();
                    assert_eq!(dict.get(Target::Root, "Item", &[key]).unwrap(), item);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(dict.get(Target::Root, "Count", &[]).unwrap(), Value::Int(400));
}

// ---------------------------------------------------------------------------------------------
// The message pump

/// `CLSID_StdGlobalInterfaceTable`.
const STD_GLOBAL_INTERFACE_TABLE: GUID = GUID::from_u128(0x0000_0323_0000_0000_c000_0000_0000_0046);

fn global_table() -> IGlobalInterfaceTable {
    // SAFETY: the system's global interface table, created in-process; the interface is owned.
    unsafe { CoCreateInstance(&STD_GLOBAL_INTERFACE_TABLE, None, CLSCTX_INPROC_SERVER) }.unwrap()
}

fn git_error(e: windows::core::Error) -> AutomationError {
    AutomationError::Com {
        hresult: e.code().0,
        context: "global interface table".into(),
        source: e,
    }
}

/// Registers the worker's root in the global interface table and returns its cookie.
fn share_root(session: &Session) -> u32 {
    session
        .submit("share", |worker, _| {
            let root = worker.target(Target::Root)?;
            // SAFETY: `root` is live on this (its own) apartment's thread; the table AddRefs it.
            unsafe { global_table().RegisterInterfaceInGlobal(&root, &IDispatch::IID) }
                .map_err(git_error)
        })
        .unwrap()
}

/// The other side of a marshaled call: `ready` fires once the proxy is unmarshaled, the thread
/// then waits for `go`, fires `calling` right before its first COM call through the proxy, and
/// sends the result on `result`.
struct Caller {
    ready: Receiver<()>,
    go: SyncSender<()>,
    calling: Receiver<()>,
    result: Receiver<Value>,
}

/// From another thread (its own STA), calls `Count` on the worker's root through a marshaled
/// proxy once told to go.
fn count_from_another_apartment(cookie: u32) -> Caller {
    let (ready_tx, ready) = mpsc::sync_channel(1);
    let (go, go_rx) = mpsc::sync_channel::<()>(1);
    let (calling_tx, calling) = mpsc::sync_channel(1);
    let (tx, result) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _apartment = ComApartment::enter().unwrap();
        let mut raw = std::ptr::null_mut();
        // SAFETY: `raw` receives an AddRef'd `IDispatch` proxy, owned below by `from_raw`.
        unsafe { global_table().GetInterfaceFromGlobal(cookie, &IDispatch::IID, &raw mut raw) }
            .unwrap();
        // SAFETY: `raw` is the non-null interface the call just returned, owned from here on.
        let proxy = unsafe { IDispatch::from_raw(raw) };
        ready_tx.send(()).unwrap();
        go_rx.recv_timeout(Duration::from_secs(30)).unwrap();
        calling_tx.send(()).unwrap();
        let id = invoke::dispid(&proxy, "Count", Access::Get, 0).unwrap();
        let result = invoke::invoke(&proxy, id, "Count", Access::Get, Vec::new(), None).unwrap();
        let converted = variant::from_variant(result.get(), &mut Budget::new(), "Count");
        let Ok(Raw::Plain(value)) = converted else { panic!("not a plain value") };
        let _ = tx.send(value);
    });
    Caller { ready, go, calling, result }
}

fn revoke(session: &Session, cookie: u32) {
    session
        .submit("revoke", move |_, _| {
            // SAFETY: revokes the entry `share_root` registered; the table releases its reference.
            unsafe { global_table().RevokeInterfaceFromGlobal(cookie) }.map_err(git_error)
        })
        .unwrap();
}

/// The evidence for the idle wait: a call marshaled into the worker's apartment from another
/// thread completes while the worker is idle, because the idle wait dispatches messages.
#[test]
fn idle_worker_serves_marshaled_calls() {
    let dict = dictionary();
    dict.call(Target::Root, "Add", &[s("x"), Value::Int(1)]).unwrap();
    let cookie = share_root(&dict);
    let caller = count_from_another_apartment(cookie);
    caller.ready.recv_timeout(Duration::from_secs(20)).unwrap();
    caller.go.send(()).unwrap();
    assert_eq!(caller.result.recv_timeout(Duration::from_secs(20)), Ok(Value::Int(1)));
    revoke(&dict, cookie);
}

/// The control: while the worker blocks without pumping (here a job waiting on a channel), the
/// same marshaled call cannot get in; it completes once the worker is back in its pumping wait.
/// The check starts only once the worker is inside the blocking job and the other thread is
/// about to make its call, so it cannot pass by checking too early.
#[test]
fn a_worker_that_does_not_pump_stalls_marshaled_calls() {
    let dict = dictionary();
    let cookie = share_root(&dict);
    let caller = count_from_another_apartment(cookie);
    caller.ready.recv_timeout(Duration::from_secs(20)).expect("no proxy");
    let (entered_tx, entered_rx) = mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
    let blocker = dict.clone();
    let blocked = std::thread::spawn(move || {
        blocker.submit("block", move |_, _| {
            let _ = entered_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(30));
            Ok(())
        })
    });
    entered_rx.recv_timeout(Duration::from_secs(10)).expect("the worker never entered the job");
    caller.go.send(()).unwrap();
    caller.calling.recv_timeout(Duration::from_secs(10)).expect("the call was never made");
    match caller.result.recv_timeout(Duration::from_millis(500)) {
        Err(mpsc::RecvTimeoutError::Timeout) => {}
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("the calling thread failed"),
        Ok(value) => panic!("the call got in although the worker did not pump: {value:?}"),
    }
    release_tx.send(()).unwrap();
    blocked.join().unwrap().unwrap();
    assert_eq!(caller.result.recv_timeout(Duration::from_secs(20)), Ok(Value::Int(0)));
    revoke(&dict, cookie);
}

// ---------------------------------------------------------------------------------------------
// Attach

#[test]
fn attach_to_a_prog_id_that_is_not_running() {
    // Registered on every Windows, but nothing puts it in the running object table.
    let connector = ActiveObject::new("Scripting.Dictionary").unwrap();
    let session = Session::start(connector, options()).unwrap();
    let err = session.attach().unwrap_err();
    assert!(
        matches!(&err, AutomationError::NotRunning { prog_id } if prog_id == "Scripting.Dictionary"),
        "{err:?}"
    );
    assert!(err.to_string().contains("not running"));
    let err = session.get(Target::Root, "Count", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::NotRunning { .. }), "{err:?}");
    assert!(!session.status().unwrap().connected);
}

#[test]
fn attach_to_an_unknown_prog_id() {
    let connector = ActiveObject::new("SeComTest.NoSuchServer.1").unwrap();
    let session = Session::start(connector, options()).unwrap();
    let err = session.attach().unwrap_err();
    assert!(matches!(err, AutomationError::UnknownProgId { .. }), "{err:?}");
    assert!(err.hresult().is_some());
    assert!(std::error::Error::source(&err).is_some(), "the COM cause is kept");
}

// ---------------------------------------------------------------------------------------------
// Conversion of hand-built variants

fn convert(v: &OwnedVariant) -> Result<Raw, AutomationError> {
    variant::from_variant(v.get(), &mut Budget::new(), "test")
}

fn plain(raw: Raw) -> Value {
    match raw {
        Raw::Plain(value) => value,
        Raw::Array(items) => Value::Array(items.into_iter().map(plain).collect()),
        Raw::Object(_) => panic!("not plain"),
    }
}

fn owned(v: VARIANT) -> OwnedVariant {
    // SAFETY: `OwnedVariant` is a transparent wrapper; it takes ownership of `v`.
    unsafe { std::mem::transmute::<VARIANT, OwnedVariant>(v) }
}

#[test]
fn hand_built_unsupported_types_are_refused() {
    let _apartment = ComApartment::enter().unwrap();
    let mut target = 5i32;
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VARENUM(VT_BYREF.0 | VT_I4.0);
    header_mut(&mut v).Anonymous.plVal = &raw mut target;
    let err = convert(&owned(v)).err().unwrap();
    assert!(matches!(err, AutomationError::UnsupportedType { vartype: 0x4003, .. }), "{err:?}");

    // Not owned: a record variant with no record must never reach `VariantClear`.
    let mut v = ManuallyDrop::new(VARIANT::default());
    header_mut(&mut v).vt = VT_RECORD;
    let err = variant::from_variant(&v, &mut Budget::new(), "record").err().unwrap();
    assert!(matches!(err, AutomationError::UnsupportedType { vartype: 36, .. }), "{err:?}");

    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VT_UI8;
    header_mut(&mut v).Anonymous.ullVal = u64::MAX;
    assert!(matches!(convert(&owned(v)), Err(AutomationError::OutOfRange { .. })));

    // A two-dimensional array.
    let bounds =
        [SAFEARRAYBOUND { cElements: 2, lLbound: 0 }, SAFEARRAYBOUND { cElements: 2, lLbound: 0 }];
    // SAFETY: creates a 2x2 array of `I4`, owned by the variant below.
    let psa = unsafe { SafeArrayCreate(VT_I4, 2, bounds.as_ptr()) };
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VARENUM(VT_ARRAY.0 | VT_I4.0);
    header_mut(&mut v).Anonymous.parray = psa;
    let err = convert(&owned(v)).err().unwrap();
    assert!(matches!(err, AutomationError::UnsupportedType { vartype: 0x2003, .. }), "{err:?}");

    // An array inside an array, both ways.
    let inner = Value::Array(vec![Value::Array(vec![Value::Int(1)])]);
    let fail = |_| Err(AutomationError::WorkerGone);
    let err = variant::to_variant(&inner, &mut Budget::new(), &fail, "nested").err().unwrap();
    assert!(matches!(err, AutomationError::UnsupportedType { .. }), "{err:?}");
    let flat = Value::Array(vec![Value::Int(1)]);
    let flat = variant::to_variant(&flat, &mut Budget::new(), &fail, "x").unwrap();
    // SAFETY: a one-element array of `VARIANT`, owned by the outer variant below.
    let psa = unsafe { SafeArrayCreateVector(VT_VARIANT, 0, 1) };
    let zero = 0i32;
    // SAFETY: index 0 is in bounds; the element is copied in.
    unsafe { SafeArrayPutElement(psa, &raw const zero, (flat.get() as *const VARIANT).cast()) }
        .unwrap();
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VARENUM(VT_ARRAY.0 | VT_VARIANT.0);
    header_mut(&mut v).Anonymous.parray = psa;
    let err = convert(&owned(v)).err().unwrap();
    assert!(matches!(err, AutomationError::UnsupportedType { vartype: 0x200C, .. }), "{err:?}");
}

#[test]
fn hand_built_arrays_of_simple_types() {
    let _apartment = ComApartment::enter().unwrap();
    // Lower bound 5: the bound is dropped, the order kept.
    let bounds = [SAFEARRAYBOUND { cElements: 3, lLbound: 5 }];
    // SAFETY: a new array of three `R8`s, owned by the variant below.
    let psa = unsafe { SafeArrayCreate(VT_R8, 1, bounds.as_ptr()) };
    for (i, x) in [(5i32, 1.5f64), (6, -2.0), (7, 3.25)] {
        // SAFETY: the index is in bounds; the value is copied.
        unsafe { SafeArrayPutElement(psa, &raw const i, (&raw const x).cast()) }.unwrap();
    }
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VARENUM(VT_ARRAY.0 | VT_R8.0);
    header_mut(&mut v).Anonymous.parray = psa;
    let value = plain(convert(&owned(v)).ok().unwrap());
    let expected = vec![Value::Float(1.5), Value::Float(-2.0), Value::Float(3.25)];
    assert_eq!(value, Value::Array(expected));

    // SAFETY: a new array of two `BSTR`s, owned by the variant below.
    let psa = unsafe { SafeArrayCreateVector(VT_BSTR, 0, 2) };
    for (i, text) in [(0i32, "a"), (1, "bc")] {
        let b = BSTR::from(text);
        // SAFETY: for `VT_BSTR` the element is passed as the BSTR itself; it is copied.
        unsafe { SafeArrayPutElement(psa, &raw const i, b.as_ptr().cast()) }.unwrap();
    }
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VARENUM(VT_ARRAY.0 | VT_BSTR.0);
    header_mut(&mut v).Anonymous.parray = psa;
    assert_eq!(plain(convert(&owned(v)).ok().unwrap()), Value::Array(vec![s("a"), s("bc")]));

    // A null array pointer is an empty array.
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VARENUM(VT_ARRAY.0 | VT_I4.0);
    assert_eq!(plain(convert(&owned(v)).ok().unwrap()), Value::Array(vec![]));
}

#[test]
fn unknown_that_answers_idispatch_is_an_object() {
    let _apartment = ComApartment::enter().unwrap();
    let counters = Arc::new(Counters::default());
    let unknown: IUnknown = Probe::dispatch(&counters, None).cast().unwrap();
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VT_UNKNOWN;
    header_mut(&mut v).Anonymous.punkVal = ManuallyDrop::new(Some(unknown));
    let raw = convert(&owned(v)).ok().unwrap();
    assert!(matches!(raw, Raw::Object(_)));
    drop(raw);
    assert_eq!(counters.live(), 0, "the variant and the converted object each released once");
    let mut v = VARIANT::default();
    header_mut(&mut v).vt = VT_UNKNOWN;
    assert_eq!(plain(convert(&owned(v)).ok().unwrap()), Value::Nothing);
}

#[test]
fn caps_are_enforced() {
    let fail = |_| Err(AutomationError::WorkerGone);
    let big = Value::Str("x".repeat(MAX_STRING_UNITS + 1));
    let err = variant::to_variant(&big, &mut Budget::new(), &fail, "big").err().unwrap();
    assert!(matches!(err, AutomationError::TooLarge { .. }), "{err:?}");
    let many = Value::Array(vec![Value::Int(0); MAX_ARRAY_ELEMENTS + 1]);
    let err = variant::to_variant(&many, &mut Budget::new(), &fail, "many").err().unwrap();
    assert!(matches!(err, AutomationError::TooLarge { .. }), "{err:?}");
    let bad = Value::Decimal(Decimal { negative: false, scale: 29, mantissa: 1 });
    let err = variant::to_variant(&bad, &mut Budget::new(), &fail, "dec");
    assert!(matches!(err, Err(AutomationError::OutOfRange { .. })));
}

// ---------------------------------------------------------------------------------------------
// Dates against the system's own conversion

#[test]
fn ole_dates_match_the_system_conversion() {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Variant::VariantTimeToSystemTime;
    for value in [-657_434.0, -36_000.75, -1.25, 0.0, 1.5, 40_000.25, 2_958_465.5] {
        let mut st = SYSTEMTIME::default();
        // SAFETY: `st` is a live local the call writes; the value is passed by copy.
        let ok = unsafe { VariantTimeToSystemTime(value, &raw mut st) };
        assert_ne!(ok, 0, "{value}");
        let ours = OleDate(value).to_civil().unwrap();
        let system = (i32::from(st.wYear), st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
        let pure = (
            ours.year,
            u16::from(ours.month),
            u16::from(ours.day),
            u16::from(ours.hour),
            u16::from(ours.minute),
            u16::from(ours.second),
        );
        assert_eq!(system, pure, "{value}");
    }
}

// ---------------------------------------------------------------------------------------------
// Review round: worker correctness

/// A result that does not fit in the handle table is released before the worker claims it, so a
/// `Release` that stalls in the server costs the caller a `Timeout`, not an untimed wait.
#[test]
fn a_result_that_does_not_fit_is_released_before_the_claim() {
    let counters = Arc::new(Counters::default());
    let (gate, entered, release) = gate();
    let session = probe_session(&counters, Some(gate), options().with_max_handles(1));
    session.attach().unwrap();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    let short = session.with_timeout(Duration::from_millis(300));
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = tx.send(short.get(Target::Root, "SlowChildren", &[]));
    });
    let outcome = rx.recv_timeout(Duration::from_secs(10));
    // Let the three slow releases finish whatever happened.
    for _ in 0..3 {
        release.send(()).unwrap();
    }
    let outcome =
        outcome.expect("the caller waited without its timeout while objects were released");
    assert!(
        matches!(&outcome, Err(AutomationError::Timeout { member, .. }) if member == "SlowChildren"),
        "{outcome:?}"
    );
    entered.recv_timeout(Duration::from_secs(10)).expect("no release started");
    let status = eventually(Duration::from_secs(10), || session.status().ok());
    assert_eq!(status.live_handles, 1);
    assert_eq!(counters.live(), 2, "root and the first child; the three were released");
}

/// Shares the root of `session` in the global interface table under `iid`.
fn share_root_as(session: &Session, iid: GUID) -> u32 {
    session
        .submit("share", move |worker, _| {
            let root: IUnknown = worker.target(Target::Root)?.cast().map_err(git_error)?;
            // SAFETY: `root` is live on this (its own) apartment's thread; the table AddRefs it.
            unsafe { global_table().RegisterInterfaceInGlobal(&root, &iid) }.map_err(git_error)
        })
        .unwrap()
}

/// A disconnect that shows up while converting a result (an `IUnknown` proxy whose object was
/// disconnected, asked for `IDispatch`) is `Disconnected` and drops the session's handles.
#[test]
fn a_disconnect_during_conversion_drops_the_session() {
    // The far object: the root of another session, shared as a bare `IUnknown` so a proxy to it
    // has to ask the server for `IDispatch`. A `Scripting.Dictionary`, not a probe: objects made
    // with `#[implement]` are agile (free-threaded marshaling), so another apartment would get
    // the object itself rather than a proxy that a disconnect can cut off.
    let far = dictionary();
    let cookie = share_root_as(&far, IUnknown::IID);
    let far_in_hook = far.clone();
    let hook: Hook = Arc::new(move || {
        let mut raw = std::ptr::null_mut();
        // SAFETY: `raw` receives an AddRef'd `IUnknown` proxy, owned below by `from_raw`.
        unsafe { global_table().GetInterfaceFromGlobal(cookie, &IUnknown::IID, &raw mut raw) }
            .unwrap();
        // SAFETY: `raw` is the non-null interface the call just returned, owned from here on.
        let proxy = unsafe { IUnknown::from_raw(raw) };
        far_in_hook
            .submit("disconnect", |worker, _| {
                let root = worker.target(Target::Root)?;
                // SAFETY: called on the object's own apartment thread; cuts every proxy off.
                unsafe { CoDisconnectObject(&root, None) }.map_err(git_error)
            })
            .unwrap();
        let mut v = VARIANT::default();
        let header = header_mut(&mut v);
        header.vt = VT_UNKNOWN;
        header.Anonymous.punkVal = ManuallyDrop::new(Some(proxy));
        v
    });
    let counters = Arc::new(Counters::default());
    let session = probe_session_with(&counters, None, Some(hook), options());
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(Target::Root, "Hook", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
    assert_eq!(counters.live(), 0, "root and child released");
    assert!(matches!(
        session.get(child.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { .. })
    ));
    far.submit("revoke", move |_, _| {
        // SAFETY: revokes the entry registered above.
        unsafe { global_table().RevokeInterfaceFromGlobal(cookie) }.map_err(git_error)
    })
    .unwrap();
}

/// A worker that dies while its call is abandoned leaves `WorkerGone`, not `Busy` forever.
#[test]
fn a_worker_that_dies_after_a_timeout_is_gone_not_busy() {
    let (entered_tx, entered_rx) = mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = mpsc::sync_channel::<()>(1);
    let connector = move || -> Result<IDispatch, AutomationError> {
        let _ = entered_tx.send(());
        let _ = release_rx.recv_timeout(Duration::from_secs(30));
        panic!("test: the connector dies");
    };
    let session = Session::start(connector, options()).unwrap();
    let err = session.with_timeout(Duration::from_millis(200)).attach().unwrap_err();
    assert!(matches!(err, AutomationError::Timeout { .. }), "{err:?}");
    entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(session.status(), Err(AutomationError::Busy { .. })));
    release_tx.send(()).unwrap();
    eventually(Duration::from_secs(10), || match session.status() {
        Err(AutomationError::WorkerGone) => Some(()),
        Err(AutomationError::Busy { .. }) => None,
        other => panic!("{other:?}"),
    });
    assert!(matches!(session.get(Target::Root, "Id", &[]), Err(AutomationError::WorkerGone)));
}

#[test]
fn huge_queue_and_handle_limits_are_safe() {
    assert_eq!(
        SessionOptions::default().with_queue_capacity(usize::MAX).queue_capacity,
        MAX_QUEUE_CAPACITY
    );
    assert_eq!(SessionOptions::default().with_queue_capacity(0).queue_capacity, 1);
    // The fields are public: set them directly, past the builder's clamp.
    let mut huge = options();
    huge.queue_capacity = usize::MAX;
    huge.max_handles = usize::MAX;
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, huge);
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(session.status().unwrap().live_handles, 1);
}

// ---------------------------------------------------------------------------------------------
// Review round: invoke and errors

/// A server that reports a type mismatch without setting `puArgErr` gets no argument blamed.
#[test]
fn a_mismatch_without_puargerr_blames_no_argument() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let args = [Value::Int(0), Value::Int(1), Value::Int(2)];
    let err = session.call(Target::Root, "MismatchNoArg", &args).unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: None, .. }), "{err:?}");
    let err = session.put(Target::Root, "MismatchNoArg", &[], Value::Int(1)).unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: None, .. }), "{err:?}");
    // A real 0 still maps (the probe's ThirdArgBad sets it).
    let err = session.call(Target::Root, "ThirdArgBad", &args).unwrap_err();
    assert!(matches!(err, AutomationError::TypeMismatch { argument: Some(2), .. }), "{err:?}");
}

#[test]
fn bstrs_are_allocated_fallibly() {
    let empty = variant::alloc_bstr(&[], "empty").unwrap();
    assert!(empty.is_empty());
    let units: Vec<u16> = "abc ✓".encode_utf16().collect();
    let bstr = variant::alloc_bstr(&units, "text").unwrap();
    assert_eq!(&*bstr, units.as_slice());
}

// ---------------------------------------------------------------------------------------------
// Busy retry: the worker's message filter

fn worker_thread(session: &Session) -> std::thread::ThreadId {
    session.submit("thread", |_, _| Ok(std::thread::current().id())).unwrap()
}

#[test]
fn the_filter_is_registered_on_the_worker_and_revoked_on_shutdown() {
    let dict = dictionary();
    let thread = worker_thread(&dict);
    assert_eq!(filter::registry::count(thread), 1);
    let present = dict.submit("filter", |_, _| Ok(filter::current_filter().is_some())).unwrap();
    assert!(present, "COM reports a filter on the worker thread");
    drop(dict);
    // Dropping the last handle waited for the worker, which revoked the filter on its way out.
    assert_eq!(filter::registry::count(thread), 0);
}

#[test]
fn the_filter_is_revoked_when_the_worker_dies() {
    let dict = dictionary();
    let thread = worker_thread(&dict);
    let err = dict
        .submit("boom", |_, _| -> Result<(), AutomationError> { panic!("test: the worker dies") })
        .unwrap_err();
    assert!(matches!(err, AutomationError::WorkerGone), "{err:?}");
    // The registration guard is dropped while the thread unwinds.
    eventually(Duration::from_secs(10), || (filter::registry::count(thread) == 0).then_some(()));
}

/// What the `Rejector` filter does with incoming calls once armed: refuse `left` of them (a
/// negative count: all) with `answer`, counting each and telling `seen`.
#[derive(Default)]
struct Rejections {
    armed: AtomicBool,
    left: AtomicI64,
    answer: AtomicU32,
    count: AtomicUsize,
    seen: Mutex<Option<SyncSender<()>>>,
}

impl Rejections {
    fn arm(&self, left: i64, answer: u32) {
        self.count.store(0, Ordering::SeqCst);
        self.left.store(left, Ordering::SeqCst);
        self.answer.store(answer, Ordering::SeqCst);
        self.armed.store(true, Ordering::SeqCst);
    }

    fn disarm(&self) {
        self.armed.store(false, Ordering::SeqCst);
    }

    fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

/// A server-side message filter that refuses calls as [`Rejections`] says.
#[implement(IMessageFilter)]
struct Rejector(Arc<Rejections>);

impl IMessageFilter_Impl for Rejector_Impl {
    fn HandleInComingCall(&self, _: u32, _: HTASK, _: u32, _: *const INTERFACEINFO) -> u32 {
        let r = &self.0;
        if !r.armed.load(Ordering::SeqCst) || r.left.load(Ordering::SeqCst) == 0 {
            return SERVERCALL_ISHANDLED.0 as u32;
        }
        if r.left.load(Ordering::SeqCst) > 0 {
            r.left.fetch_sub(1, Ordering::SeqCst);
        }
        r.count.fetch_add(1, Ordering::SeqCst);
        if let Some(seen) = r.seen.lock().unwrap().as_ref() {
            let _ = seen.try_send(());
        }
        r.answer.load(Ordering::SeqCst)
    }

    fn RetryRejectedCall(&self, _: HTASK, _: u32, _: u32) -> u32 {
        u32::MAX
    }

    fn MessagePending(&self, _: HTASK, _: u32, _: u32) -> u32 {
        PENDINGMSG_WAITDEFPROCESS.0 as u32
    }
}

thread_local! {
    /// The `Rejector` registration on the far session's worker thread.
    static INSTALLED: RefCell<Option<FilterRegistration>> = const { RefCell::new(None) };
}

const LATER: u32 = SERVERCALL_RETRYLATER.0 as u32;
const REJECTED: u32 = SERVERCALL_REJECTED.0 as u32;

/// A `Scripting.Dictionary` on its own session's worker, whose filter is swapped for a
/// `Rejector`, shared in the global interface table. Apartment-threaded, so another apartment
/// reaches it only through a proxy, and every call crosses the far worker's message filter.
struct BusyServer {
    far: Session,
    cookie: u32,
    rejections: Arc<Rejections>,
}

fn busy_server() -> BusyServer {
    let far = dictionary();
    let cookie = share_root(&far);
    let rejections = Arc::new(Rejections::default());
    let shared = Arc::clone(&rejections);
    far.submit("install", move |_, _| {
        let rejector: IMessageFilter = Rejector(shared).into();
        let registration = FilterRegistration::register(&rejector).map_err(git_error)?;
        INSTALLED.with(|i| *i.borrow_mut() = Some(registration));
        Ok(())
    })
    .unwrap();
    BusyServer { far, cookie, rejections }
}

impl Drop for BusyServer {
    fn drop(&mut self) {
        self.rejections.disarm();
        let _ = self.far.submit("uninstall", |_, _| {
            INSTALLED.with(|i| drop(i.borrow_mut().take()));
            Ok(())
        });
        revoke(&self.far, self.cookie);
    }
}

/// A proxy to the shared object, unmarshaled on the calling thread.
fn proxy(cookie: u32) -> Result<IDispatch, AutomationError> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` receives an AddRef'd `IDispatch` proxy, owned below by `from_raw`.
    unsafe { global_table().GetInterfaceFromGlobal(cookie, &IDispatch::IID, &raw mut raw) }
        .map_err(git_error)?;
    // SAFETY: `raw` is the non-null interface the call just returned, owned from here on.
    Ok(unsafe { IDispatch::from_raw(raw) })
}

/// A session whose root is a proxy to the busy server's dictionary, attached.
fn near(server: &BusyServer, timeout: Duration) -> Session {
    let cookie = server.cookie;
    let session =
        Session::start(move || proxy(cookie), options().with_call_timeout(timeout)).unwrap();
    session.attach().unwrap();
    session
}

/// The control and the evidence the retry path runs: without a message filter a refused call
/// fails at the first refusal; through the worker it is retried, with waits, until accepted.
#[test]
fn a_busy_server_is_retried_until_it_accepts() {
    let server = busy_server();
    let rejections = Arc::clone(&server.rejections);
    let cookie = server.cookie;
    let control = std::thread::spawn(move || {
        let _apartment = ComApartment::enter().unwrap();
        let proxy = proxy(cookie).unwrap();
        rejections.arm(-1, LATER);
        let started = Instant::now();
        let outcome = invoke::dispid(&proxy, "Count", Access::Get, 0);
        let took = started.elapsed();
        rejections.disarm();
        (outcome, took)
    });
    let (outcome, took) = control.join().unwrap();
    let err = outcome.unwrap_err();
    // Observed: COM without a filter cancels at the first refusal with `RPC_E_CALL_REJECTED`,
    // the same code a filter's -1 produces.
    assert!(
        matches!(&err, AutomationError::ServerBusy { hresult, .. } if *hresult == RPC_E_CALL_REJECTED.0),
        "{err:?}"
    );
    assert_eq!(server.rejections.count(), 1, "no filter, no retry");
    assert!(took < Duration::from_secs(5), "{took:?}");

    let session = near(&server, Duration::from_secs(30));
    server.rejections.arm(3, LATER);
    let started = Instant::now();
    assert_eq!(session.get(Target::Root, "Count", &[]).unwrap(), Value::Int(0));
    let took = started.elapsed();
    assert_eq!(server.rejections.count(), 3, "refused three times, then served");
    // The filter asked for waits of 100, 100 and 200 ms: COM waited, it did not spin.
    assert!(took >= Duration::from_millis(350), "{took:?}");
}

/// A server that never accepts: the retries stop a margin before the caller's timeout, so the
/// caller gets `ServerBusy` inside its own timeout, and the worker is free again at once.
#[test]
fn a_server_that_stays_busy_is_server_busy_inside_the_timeout() {
    let server = busy_server();
    let timeout = Duration::from_millis(1500);
    let session = near(&server, timeout);
    assert_eq!(
        session.dialog_state(),
        DialogState::Unknown { why: WhyUnknown::NoWindowProperty },
        "a dictionary has no window"
    );
    server.rejections.arm(-1, LATER);
    let started = Instant::now();
    let err = session.get(Target::Root, "Count", &[]).unwrap_err();
    let took = started.elapsed();
    match &err {
        AutomationError::ServerBusy { member, waited, hresult } => {
            assert_eq!(member, "Count");
            assert_eq!(*hresult, RPC_E_CALL_REJECTED.0, "the filter cancelled");
            assert!(*waited >= Duration::from_secs(1) && *waited < timeout, "{waited:?}");
        }
        other => panic!("expected ServerBusy, got {other:?}"),
    }
    assert!(err.is_unresponsive());
    assert!(took < timeout, "{took:?}");
    assert!(server.rejections.count() >= 3, "{}", server.rejections.count());
    // The call returned, so the worker is not busy.
    server.rejections.disarm();
    assert_eq!(session.get(Target::Root, "Count", &[]).unwrap(), Value::Int(0));
}

/// `SERVERCALL_REJECTED` is not something waiting fixes: no retry.
#[test]
fn a_rejected_call_is_not_retried() {
    let server = busy_server();
    let session = near(&server, Duration::from_secs(30));
    server.rejections.arm(-1, REJECTED);
    let started = Instant::now();
    let err = session.get(Target::Root, "Count", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ServerBusy { hresult, .. } if *hresult == RPC_E_CALL_REJECTED.0),
        "{err:?}"
    );
    assert_eq!(server.rejections.count(), 1);
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A caller that has given up stops the retries at the next refusal, with a minute of budget
/// left.
#[test]
fn an_abandoned_caller_stops_the_retries() {
    let server = busy_server();
    let session = near(&server, Duration::from_secs(120));
    let (seen_tx, seen) = mpsc::sync_channel(64);
    *server.rejections.seen.lock().unwrap() = Some(seen_tx);
    server.rejections.arm(-1, LATER);
    let gone = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&gone);
    let worker = session.clone();
    let call = std::thread::spawn(move || {
        worker.submit("abandoned", move |worker, _| {
            let root = worker.target(Target::Root)?;
            let deadline = Instant::now() + Duration::from_secs(60);
            let _scope = CallScope::enter(Instant::now(), Some(deadline), flag);
            invoke::dispid(&root, "Count", Access::Get, 0)
        })
    });
    seen.recv_timeout(Duration::from_secs(20)).expect("the call was never refused");
    let marked = Instant::now();
    gone.store(true, Ordering::SeqCst);
    let err = call.join().unwrap().unwrap_err();
    assert!(
        matches!(&err, AutomationError::ServerBusy { hresult, .. } if *hresult == RPC_E_CALL_REJECTED.0),
        "{err:?}"
    );
    assert!(marked.elapsed() < Duration::from_secs(10), "{:?}", marked.elapsed());
}

// ---------------------------------------------------------------------------------------------
// The main window and the dialog probe

/// The worker reads `hWnd` at attach; the probe then answers from the calling thread while the
/// worker is stuck in a call, sees a dialog appear, and forgets the window on a disconnect.
#[test]
fn the_dialog_probe_answers_while_the_worker_is_stuck() {
    let main = TestWindow::new("main", None, true);
    let counters = Arc::new(Counters::default());
    let (gate, entered, release) = gate();
    let session = probe_session_full(&counters, Some(gate), None, Some(main.raw()), options());
    assert_eq!(session.dialog_state(), DialogState::Unknown { why: WhyUnknown::NotAttached });
    session.attach().unwrap();
    pump();
    assert_eq!(session.dialog_state(), DialogState::None);
    let short = session.with_timeout(Duration::from_millis(200));
    let caller = std::thread::spawn(move || short.call(Target::Root, "Block", &[]));
    entered.recv_timeout(Duration::from_secs(10)).expect("the call never started");
    let err = caller.join().unwrap().unwrap_err();
    assert!(matches!(err, AutomationError::Timeout { .. }) && err.is_unresponsive(), "{err:?}");
    assert!(matches!(session.status(), Err(AutomationError::Busy { .. })));
    // A dialog opens while the worker is stuck.
    let dialog = TestWindow::new("Save changes?", Some(&main), true);
    main.enable(false);
    pump();
    let started = Instant::now();
    let state = session.dialog_state();
    assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    assert_eq!(
        state,
        DialogState::Modal {
            title: "Save changes?".to_owned(),
            title_truncated: false,
            class: window::testing::CLASS.to_owned(),
        }
    );
    release.send(()).unwrap();
    eventually(Duration::from_secs(10), || session.status().ok());
    // A disconnect forgets the window; the next attach reads it again.
    let err = session.call(Target::Root, "Disconnect", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    assert_eq!(session.dialog_state(), DialogState::Unknown { why: WhyUnknown::NotAttached });
    drop(dialog);
    main.enable(true);
    session.attach().unwrap();
    pump();
    assert_eq!(session.dialog_state(), DialogState::None);
    // Once the window is gone, so is the answer.
    drop(main);
    assert_eq!(session.dialog_state(), DialogState::Unknown { why: WhyUnknown::WindowGone });
}

#[test]
fn a_root_without_a_usable_window_leaves_the_state_unknown() {
    let dict = dictionary();
    dict.attach().unwrap();
    assert_eq!(dict.dialog_state(), DialogState::Unknown { why: WhyUnknown::NoWindowProperty });
    let counters = Arc::new(Counters::default());
    let gone = TestWindow::new("gone", None, false).raw();
    for raw in [0, gone] {
        let session = probe_session_full(&counters, None, None, Some(raw), options());
        session.attach().unwrap();
        assert_eq!(
            session.dialog_state(),
            DialogState::Unknown { why: WhyUnknown::NotAWindow },
            "{raw}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// One object gone while the server lives (issue #39)

/// A child that reports a server-gone `HRESULT` while the root still answers: only that handle
/// goes, with `ObjectGone`; the root, the other handles and the epoch stay. Every code of the
/// disconnect list takes this path.
#[test]
fn a_child_that_went_away_is_object_gone_and_the_rest_stays() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(counters.live(), 3);
    assert_eq!(session.status().unwrap().live_handles, 2);
    let err = session.call(a.into(), "Vanish", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "Vanish" && *hresult == RPC_E_DISCONNECTED.0),
        "{err:?}"
    );
    assert_eq!(err.hresult(), Some(RPC_E_DISCONNECTED.0));
    assert!(!err.is_unresponsive());
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1, "one probe of the root");
    assert_eq!(counters.live(), 2, "root and b; a was released");
    assert!(matches!(
        session.get(a.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { handle }) if handle == a
    ));
    assert!(session.get(b.into(), "Id", &[]).is_ok());
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!(after.epoch, before.epoch);
    assert_eq!(after.live_handles, 1);
    assert_eq!(counters.connects.load(Ordering::SeqCst), 1, "no reattach");
    // Every server-gone code of the list, on a fresh child each time.
    for hr in invoke::DISCONNECT_HRESULTS {
        counters.vanish_code.store(hr.0, Ordering::SeqCst);
        let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
        let err = session.get(child.into(), "Vanish", &[]).unwrap_err();
        assert!(
            matches!(err, AutomationError::ObjectGone { hresult, .. } if hresult == hr.0),
            "{hr:?}: {err:?}"
        );
        assert!(session.get(child.into(), "Id", &[]).is_err());
    }
    assert_eq!(counters.live(), 2);
    assert_eq!(session.status().unwrap(), after);
}

/// The root probe fails with a server-gone code: a full disconnect, as before.
#[test]
fn a_child_gone_with_a_dead_root_disconnects_fully() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.call(a.into(), "Vanish", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Disconnected { member, hresult } if member == "Vanish" && *hresult == RPC_E_DISCONNECTED.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 0, "root and both children released");
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
    for h in [a, b] {
        assert!(matches!(
            session.get(h.into(), "Id", &[]),
            Err(AutomationError::StaleHandle { .. })
        ));
    }
    counters.root_answer.store(0, Ordering::SeqCst);
    let again = session.attach().unwrap();
    assert!(again.connected);
    assert_ne!(again.epoch, before.epoch);
    assert_eq!(again.live_handles, 0);
    assert_eq!(counters.connects.load(Ordering::SeqCst), 2);
}

/// The root probe fails some other way: a full disconnect too, keeping the original error (the
/// child's member and `HRESULT`), not the probe's.
#[test]
fn a_root_probe_that_fails_otherwise_disconnects_with_the_original_cause() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.root_answer.store(E_FAIL.0, Ordering::SeqCst);
    counters.vanish_code.store(CO_E_OBJNOTCONNECTED.0, Ordering::SeqCst);
    let err = session.call(a.into(), "Vanish", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Disconnected { member, hresult } if member == "Vanish" && *hresult == CO_E_OBJNOTCONNECTED.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 0);
    assert_eq!(session.status().unwrap().live_handles, 0);
    assert!(!session.status().unwrap().connected);
}

/// The root refuses the probe as busy: the server is there, so `ObjectGone`, and no live handle
/// is dropped.
#[test]
fn a_busy_root_probe_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    for (busy, gone) in [(RPC_E_CALL_REJECTED, a), (RPC_E_SERVERCALL_RETRYLATER, b)] {
        counters.root_answer.store(busy.0, Ordering::SeqCst);
        let err = session.call(gone.into(), "Vanish", &[]).unwrap_err();
        assert!(
            matches!(err, AutomationError::ObjectGone { hresult, .. } if hresult == RPC_E_DISCONNECTED.0),
            "{busy:?}: {err:?}"
        );
    }
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 2);
    assert_eq!(counters.live(), 1, "only the root");
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 0));
    counters.root_answer.store(0, Ordering::SeqCst);
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
}

/// A server-gone code from a call on the root is a full disconnect without any probe.
#[test]
fn a_disconnect_on_the_root_makes_no_probe() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.call(Target::Root, "Vanish", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0, "no probe");
    assert_eq!(counters.live(), 0);
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
    // The same through type information: the root's own failure, no probe.
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    session.attach().unwrap();
    let probes = counters.root_probes.load(Ordering::SeqCst);
    let err = session.type_name(Target::Root).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    // `type_name` itself asked once; nothing more.
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), probes + 1);
    assert_ne!(session.status().unwrap().epoch, before.epoch);
    assert!(!session.status().unwrap().connected);
}

/// `type_name` on a child whose object went away follows the same rule.
#[test]
fn type_name_on_a_gone_child_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.children_gone.store(true, Ordering::SeqCst);
    let err = session.type_name(a.into()).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, .. } if member == "type information"),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 2, "root and b");
    assert!(session.get(b.into(), "Id", &[]).is_ok());
    assert_eq!(session.status().unwrap().live_handles, 1);
}

/// A hook that, on each call, takes the next far session, cuts its root off and returns a bare
/// `IUnknown` proxy to it, so converting the result (asking for `IDispatch`) fails with a
/// server-gone code. Each far root can be cut off once only: the global interface table hands out
/// no proxy to an object already cut off.
fn cut_off_unknown(fars: Vec<(Session, u32)>) -> Hook {
    let fars = Mutex::new(fars);
    Arc::new(move || {
        let (far, cookie) = fars.lock().unwrap().remove(0);
        let mut raw = std::ptr::null_mut();
        // SAFETY: `raw` receives an AddRef'd `IUnknown` proxy, owned below by `from_raw`.
        unsafe { global_table().GetInterfaceFromGlobal(cookie, &IUnknown::IID, &raw mut raw) }
            .unwrap();
        // SAFETY: `raw` is the non-null interface the call just returned, owned from here on.
        let proxy = unsafe { IUnknown::from_raw(raw) };
        far.submit("disconnect", move |worker, _| {
            let root = worker.target(Target::Root)?;
            // SAFETY: called on the object's own apartment thread; cuts every proxy off.
            unsafe { CoDisconnectObject(&root, None) }.map_err(git_error)?;
            // SAFETY: revokes the entry registered by the test; the table releases it.
            unsafe { global_table().RevokeInterfaceFromGlobal(cookie) }.map_err(git_error)
        })
        .unwrap();
        let mut v = VARIANT::default();
        let header = header_mut(&mut v);
        header.vt = VT_UNKNOWN;
        header.Anonymous.punkVal = ManuallyDrop::new(Some(proxy));
        v
    })
}

/// A disconnect noticed while converting the result of a call on a handle: the root answers,
/// so `ObjectGone`; the object that went away never got a handle, and the target, which
/// answered the call, stays live. With a dead root it is a full disconnect.
#[test]
fn a_disconnect_during_conversion_on_a_handle_is_object_gone() {
    let fars: Vec<(Session, u32)> = (0..2)
        .map(|_| {
            let far = dictionary();
            let cookie = share_root_as(&far, IUnknown::IID);
            (far, cookie)
        })
        .collect();
    let counters = Arc::new(Counters::default());
    let hook = cut_off_unknown(fars);
    let session = probe_session_with(&counters, None, Some(hook), options());
    let before = session.attach().unwrap();
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let other = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(child.into(), "Hook", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "the result of Hook" && invoke::is_disconnect(HRESULT(*hresult))),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 3, "root and both children");
    assert!(session.get(child.into(), "Id", &[]).is_ok(), "the target stays live");
    assert!(session.get(other.into(), "Id", &[]).is_ok());
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 2));
    // With the root gone as well: a full disconnect.
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.get(child.into(), "Hook", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 2);
    assert_eq!(counters.live(), 0);
    assert_eq!(session.status().unwrap().live_handles, 0);
}

/// Registers `object` in the global interface table as `IDispatch`.
fn share(object: &IDispatch) -> Result<u32, AutomationError> {
    // SAFETY: `object` is live on the calling (its own) apartment's thread; the table AddRefs it.
    unsafe { global_table().RegisterInterfaceInGlobal(object, &IDispatch::IID) }.map_err(git_error)
}

/// Adds the object `make` gives, on `far`'s worker, to `far`'s root dictionary under `key`, and
/// shares it in the global interface table; returns the cookie.
fn far_add(
    far: &Session,
    key: &str,
    make: impl FnOnce() -> Result<IDispatch, AutomationError> + Send + 'static,
) -> u32 {
    let key = key.to_owned();
    far.submit("add", move |worker, _| {
        let root = worker.target(Target::Root)?;
        let object = make()?;
        let cookie = share(&object)?;
        let args = vec![owned(plain_variant(&s(&key))), owned(object_variant(object))];
        let id = invoke::dispid(&root, "Add", Access::Call, 2)?;
        invoke::invoke(&root, id, "Add", Access::Call, args, None)?;
        Ok(cookie)
    })
    .unwrap()
}

/// Cuts every proxy to the object shared under `cookie` off; runs on `owner`, the session whose
/// worker is the object's apartment.
fn cut_off(owner: &Session, cookie: u32) {
    owner
        .submit("cut off", move |_, _| {
            // On its own apartment the table hands out the object itself, not a proxy.
            let object = proxy(cookie)?;
            // SAFETY: called on the object's own apartment thread; cuts every proxy off.
            unsafe { CoDisconnectObject(&object, None) }.map_err(git_error)
        })
        .unwrap();
}

/// Revokes `cookies` from the global interface table, on `owner`'s worker.
fn revoke_all(owner: &Session, cookies: Vec<u32>) {
    owner
        .submit("revoke", move |_, _| {
            for cookie in cookies {
                // SAFETY: revokes an entry this test registered; the table releases it.
                unsafe { global_table().RevokeInterfaceFromGlobal(cookie) }.map_err(git_error)?;
            }
            Ok(())
        })
        .unwrap();
}

/// The evidence with real proxies: a far session's root dictionary holds two more dictionaries;
/// the near session reaches all three through proxies. Cutting one child off with
/// `CoDisconnectObject` while the root stays: `ObjectGone`, that handle stale, the other works,
/// same epoch, one handle fewer. Cutting the root and the other child off too: a full
/// disconnect, and the next attach starts a new epoch.
#[test]
fn cutting_one_object_off_is_object_gone_and_cutting_the_root_off_disconnects() {
    let far = dictionary();
    let root_cookie = share_root(&far);
    let b_cookie = far_add(&far, "b", || create("Scripting.Dictionary"));
    let c_cookie = far_add(&far, "c", || create("Scripting.Dictionary"));
    let connects = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&connects);
    // The first attach gets the proxy; later ones a fresh in-process dictionary.
    let connector = move || {
        if seen.fetch_add(1, Ordering::SeqCst) == 0 {
            proxy(root_cookie)
        } else {
            create("Scripting.Dictionary")
        }
    };
    let near = Session::start(connector, options()).unwrap();
    let before = near.attach().unwrap();
    let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
    let c = handle(near.get(Target::Root, "Item", &[s("c")]).unwrap());
    near.call(b.into(), "Add", &[s("k"), Value::Int(1)]).unwrap();
    assert_eq!(near.get(b.into(), "Count", &[]).unwrap(), Value::Int(1));
    assert_eq!(near.get(c.into(), "Count", &[]).unwrap(), Value::Int(0));
    assert_eq!(near.status().unwrap().live_handles, 2);

    cut_off(&far, b_cookie);
    let err = near.get(b.into(), "Count", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "Count" && cut_off_code(*hresult)),
        "{err:?}"
    );
    assert!(matches!(near.get(b.into(), "Count", &[]), Err(AutomationError::StaleHandle { .. })));
    assert_eq!(near.get(c.into(), "Count", &[]).unwrap(), Value::Int(0));
    assert_eq!(near.get(Target::Root, "Count", &[]).unwrap(), Value::Int(2));
    let after = near.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
    assert_eq!(connects.load(Ordering::SeqCst), 1, "no reattach");

    cut_off(&far, root_cookie);
    cut_off(&far, c_cookie);
    let err = near.get(c.into(), "Count", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    let gone = near.status().unwrap();
    assert!(!gone.connected);
    assert_eq!(gone.live_handles, 0);
    assert!(matches!(near.get(c.into(), "Count", &[]), Err(AutomationError::StaleHandle { .. })));
    let again = near.attach().unwrap();
    assert!(again.connected);
    assert_ne!(again.epoch, before.epoch);
    assert_eq!(again.live_handles, 0);
    assert_eq!(connects.load(Ordering::SeqCst), 2);
    drop(near);
    revoke_all(&far, vec![root_cookie, b_cookie, c_cookie]);
}

/// The root probe is a real round trip: a server that refuses calls counts it, and the worker's
/// filter retries it like any call.
#[test]
fn the_root_probe_crosses_the_apartment() {
    let server = busy_server();
    let near = near(&server, Duration::from_secs(30));
    let probe = |near: &Session| {
        near.submit("probe", |worker, _| Ok(invoke::probe(&worker.target(Target::Root)?))).unwrap()
    };
    server.rejections.arm(1, LATER);
    assert_eq!(probe(&near), invoke::Liveness::Alive);
    assert_eq!(server.rejections.count(), 1, "refused once, retried, answered");
    // Refused for good: busy, within the request's budget.
    let short = near.with_timeout(Duration::from_millis(1500));
    server.rejections.arm(-1, LATER);
    let started = Instant::now();
    assert_eq!(probe(&short), invoke::Liveness::Busy);
    assert!(started.elapsed() < Duration::from_millis(1500), "{:?}", started.elapsed());
    assert!(server.rejections.count() >= 2, "{}", server.rejections.count());
    server.rejections.disarm();
    assert_eq!(probe(&near), invoke::Liveness::Alive);
}

/// On a cut-off root the probe fails with a server-gone code.
#[test]
fn the_root_probe_fails_on_a_disconnected_root() {
    let far = dictionary();
    let cookie = share_root(&far);
    let near = Session::start(move || proxy(cookie), options()).unwrap();
    near.attach().unwrap();
    let probe = |near: &Session| {
        near.submit("probe", |worker, _| Ok(invoke::probe(&worker.target(Target::Root)?))).unwrap()
    };
    assert_eq!(probe(&near), invoke::Liveness::Alive);
    cut_off(&far, cookie);
    assert_eq!(probe(&near), invoke::Liveness::Gone);
    drop(near);
    revoke(&far, cookie);
}

/// The probe runs inside the caller's request: a root that keeps refusing as busy makes the
/// probe give up inside the caller's timeout, and the answer is `ObjectGone` (the server is
/// there), keeping the other handles.
#[test]
fn a_root_that_stays_busy_during_the_probe_is_object_gone_inside_the_timeout() {
    let server = busy_server();
    // The child lives in another apartment than the root, so only the root refuses.
    let other = dictionary();
    let b_cookie = share_root(&other);
    let b_in_far = far_add(&server.far, "b", move || proxy(b_cookie));
    let c_cookie = far_add(&server.far, "c", || create("Scripting.Dictionary"));
    let timeout = Duration::from_millis(1500);
    let near = near(&server, timeout);
    let before = near.status().unwrap();
    let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
    let c = handle(near.get(Target::Root, "Item", &[s("c")]).unwrap());
    assert_eq!(near.get(b.into(), "Count", &[]).unwrap(), Value::Int(0));
    cut_off(&other, b_cookie);
    server.rejections.arm(-1, LATER);
    let started = Instant::now();
    let err = near.get(b.into(), "Count", &[]).unwrap_err();
    let took = started.elapsed();
    server.rejections.disarm();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "Count" && cut_off_code(*hresult)),
        "{err:?}"
    );
    assert!(took < timeout, "{took:?}");
    assert!(server.rejections.count() >= 1, "the probe reached the busy root");
    let after = near.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
    assert_eq!(near.get(c.into(), "Count", &[]).unwrap(), Value::Int(0));
    drop(near);
    revoke_all(&server.far, vec![b_in_far, c_cookie]);
    revoke(&other, b_cookie);
}

// ---------------------------------------------------------------------------------------------
// `E_NOINTERFACE` from a dead proxy

/// A code a call on a cut-off proxy fails with: a server-gone one, or `E_NOINTERFACE` (see
/// `invoke::is_gone_candidate`).
fn cut_off_code(hresult: i32) -> bool {
    invoke::is_disconnect(HRESULT(hresult)) || hresult == E_NOINTERFACE.0
}

/// `E_NOINTERFACE` from a child whose own probe then fails with a server-gone code (or with
/// `E_NOINTERFACE` again), root alive: the child is gone, `ObjectGone` with the call's code,
/// that handle released, the rest kept.
#[test]
fn e_nointerface_from_a_child_that_is_gone_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let keep = handle(session.get(Target::Root, "Child", &[]).unwrap());
    for (round, answer) in
        [RPC_E_DISCONNECTED, CO_E_OBJNOTCONNECTED, E_NOINTERFACE].into_iter().enumerate()
    {
        let gone = handle(session.get(Target::Root, "Child", &[]).unwrap());
        counters.child_answer.store(answer.0, Ordering::SeqCst);
        let err = session.get(gone.into(), "NoInterface", &[]).unwrap_err();
        counters.child_answer.store(0, Ordering::SeqCst);
        assert!(
            matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "NoInterface" && *hresult == E_NOINTERFACE.0),
            "{answer:?}: {err:?}"
        );
        let n = round.saturating_add(1);
        assert_eq!(counters.child_probes.load(Ordering::SeqCst), n, "one probe of the handle");
        assert_eq!(counters.root_probes.load(Ordering::SeqCst), n, "then one of the root");
        assert!(matches!(
            session.get(gone.into(), "Id", &[]),
            Err(AutomationError::StaleHandle { .. })
        ));
        assert!(session.get(keep.into(), "Id", &[]).is_ok());
        assert_eq!(counters.live(), 2, "root and keep");
    }
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

/// The same with the root gone too: a full disconnect.
#[test]
fn e_nointerface_from_a_gone_child_with_a_dead_root_disconnects_fully() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.get(a.into(), "NoInterface", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Disconnected { member, hresult } if member == "NoInterface" && *hresult == E_NOINTERFACE.0),
        "{err:?}"
    );
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 0);
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
}

/// `E_NOINTERFACE` from a child that answers its probe (or refuses it as busy, or fails it some
/// other way) is that member's own answer: a plain `Com` error, no root probe, nothing released.
#[test]
fn e_nointerface_from_a_live_child_stays_a_com_error() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    for (answer, probes) in
        [(0, 1), (RPC_E_SERVERCALL_RETRYLATER.0, 2), (RPC_E_CALL_REJECTED.0, 3), (E_FAIL.0, 4)]
    {
        counters.child_answer.store(answer, Ordering::SeqCst);
        let err = session.get(a.into(), "NoInterface", &[]).unwrap_err();
        assert!(
            matches!(&err, AutomationError::Com { hresult, .. } if *hresult == E_NOINTERFACE.0),
            "{answer:#010X}: {err:?}"
        );
        assert_eq!(counters.child_probes.load(Ordering::SeqCst), probes, "{answer:#010X}");
    }
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0);
    counters.child_answer.store(0, Ordering::SeqCst);
    assert!(session.get(a.into(), "Id", &[]).is_ok(), "the handle stays live");
    assert_eq!(counters.live(), 2);
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

/// `E_NOINTERFACE` on the root is a plain `Com` error: no probe of any kind.
#[test]
fn e_nointerface_on_the_root_is_a_com_error_without_a_probe() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(Target::Root, "NoInterface", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Com { hresult, .. } if *hresult == E_NOINTERFACE.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0);
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 0);
    assert_eq!(counters.live(), 2);
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

/// The result conversion's `E_NOINTERFACE` (an `IUnknown` that is no `IDispatch`) on a handle is
/// `UnsupportedType`, as before: it is no candidate, so no probe runs and nothing is released.
#[test]
fn a_result_that_is_no_automation_object_is_not_a_gone_candidate() {
    let counters = Arc::new(Counters::default());
    let hook: Hook = Arc::new(|| {
        let plain: IUnknown = Rejector(Arc::new(Rejections::default())).into();
        let mut v = VARIANT::default();
        let header = header_mut(&mut v);
        header.vt = VT_UNKNOWN;
        header.Anonymous.punkVal = ManuallyDrop::new(Some(plain));
        v
    });
    let session = probe_session_with(&counters, None, Some(hook), options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(a.into(), "Hook", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::UnsupportedType { .. }), "{err:?}");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0);
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 0);
    assert!(session.get(a.into(), "Id", &[]).is_ok());
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

/// Threads that keep marshaling fresh dictionaries between apartments of this process until
/// `stop`: the server-side activity that makes a cut-off proxy answer `E_NOINTERFACE`.
fn marshal_churn(threads: usize, stop: &Arc<AtomicBool>) -> Vec<std::thread::JoinHandle<()>> {
    (0..threads)
        .map(|_| {
            let stop = Arc::clone(stop);
            std::thread::spawn(move || {
                let owner = dictionary();
                let user = dictionary();
                while !stop.load(Ordering::SeqCst) {
                    let cookie = owner
                        .submit("make", |_, _| share(&create("Scripting.Dictionary")?))
                        .unwrap();
                    user.submit("use", move |_, _| {
                        invoke::dispid(&proxy(cookie)?, "Count", Access::Get, 0)
                    })
                    .unwrap();
                    revoke(&owner, cookie);
                }
            })
        })
        .collect()
}

/// The evidence with real proxies, and the production rule under it: while this process keeps
/// marshaling other interfaces, a call through a proxy whose object was cut off with
/// `CoDisconnectObject` fails now with `RPC_E_DISCONNECTED`, now with `E_NOINTERFACE` (about one
/// in ten here, measured). Either way the session answers `ObjectGone`, and that handle is stale
/// afterwards while the root stays. Before the handle probe, the `E_NOINTERFACE` trials were a
/// plain `Com` error and kept the dead handle.
#[test]
fn a_cut_off_proxy_can_answer_e_nointerface_and_is_object_gone_either_way() {
    let stop = Arc::new(AtomicBool::new(false));
    let churn = marshal_churn(8, &stop);
    let mut no_interface = 0_usize;
    for _ in 0..60 {
        let other = dictionary();
        let cookie = share_root(&other);
        let near = dictionary();
        near.submit("hold", move |worker, _| {
            let root = worker.target(Target::Root)?;
            let args = vec![owned(plain_variant(&s("b"))), owned(object_variant(proxy(cookie)?))];
            let id = invoke::dispid(&root, "Add", Access::Call, 2)?;
            invoke::invoke(&root, id, "Add", Access::Call, args, None).map(drop)
        })
        .unwrap();
        let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
        assert_eq!(near.get(b.into(), "Count", &[]).unwrap(), Value::Int(0));
        cut_off(&other, cookie);
        // Give the churn time to reuse what the cut freed.
        std::thread::sleep(Duration::from_millis(20));
        let err = near.get(b.into(), "Count", &[]).unwrap_err();
        match &err {
            AutomationError::ObjectGone { hresult, .. } if *hresult == E_NOINTERFACE.0 => {
                no_interface = no_interface.saturating_add(1);
            }
            AutomationError::ObjectGone { hresult, .. } if cut_off_code(*hresult) => {}
            _ => panic!("{err:?}"),
        }
        assert!(matches!(
            near.get(b.into(), "Count", &[]),
            Err(AutomationError::StaleHandle { .. })
        ));
        assert_eq!(near.get(Target::Root, "Count", &[]).unwrap(), Value::Int(1));
        assert_eq!(near.status().unwrap().live_handles, 0);
        revoke(&other, cookie);
    }
    stop.store(true, Ordering::SeqCst);
    for thread in churn {
        thread.join().unwrap();
    }
    eprintln!("{no_interface} of 60 cut-off calls answered E_NOINTERFACE");
}

// EXPERIMENT-BEGIN (temporary, not committed)
#[test]
#[ignore = "experiment"]
fn zz_experiment_cut_off_codes() {
    let mode = std::env::var("EXP_MODE").unwrap_or_default();
    let n: usize = std::env::var("EXP_N").ok().and_then(|v| v.parse().ok()).unwrap_or(50);
    let delay: u64 = std::env::var("EXP_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut tally: std::collections::BTreeMap<String, usize> = Default::default();
    for _ in 0..n {
        let other = dictionary();
        let b_cookie = share_root(&other);
        let code = if mode == "single" {
            let near = Session::start(dictionary_connector(), options()).unwrap();
            near.attach().unwrap();
            // keep a proxy on the near worker across requests: use a handle via a dictionary
            let h = near
                .submit("hold", move |worker, _| {
                    let b = proxy(b_cookie)?;
                    let root = worker.target(Target::Root)?;
                    let args = vec![owned(plain_variant(&s("b"))), owned(object_variant(b))];
                    let id = invoke::dispid(&root, "Add", Access::Call, 2)?;
                    invoke::invoke(&root, id, "Add", Access::Call, args, None)?;
                    Ok(())
                })
                .unwrap();
            let _ = h;
            let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
            near.get(b.into(), "Count", &[]).unwrap();
            if std::env::var("EXP_NOCUT").is_err() {
                cut_off(&other, b_cookie);
            }
            std::thread::sleep(Duration::from_millis(delay));
            let r = near.submit("raw", move |worker, _| {
                let d = worker.target(b.into())?;
                let first = invoke::dispid(&d, "Count", Access::Get, 0)
                    .err()
                    .and_then(|e| e.hresult())
                    .unwrap_or(0);
                if first == windows::Win32::Foundation::E_NOINTERFACE.0 {
                    // SAFETY: experiment.
                    let tic =
                        unsafe { d.GetTypeInfoCount() }.err().map(|e| e.code().0).unwrap_or(0);
                    let again = invoke::dispid(&d, "Count", Access::Get, 0)
                        .err()
                        .and_then(|e| e.hresult())
                        .unwrap_or(0);
                    eprintln!("EXP follow-up: tic={tic:#010X} again={again:#010X}");
                }
                Ok(first)
            });
            r.unwrap()
        } else {
            let far = dictionary();
            let root_cookie = share_root(&far);
            let b_in_far = far_add(&far, "b", move || proxy(b_cookie));
            let near = Session::start(move || proxy(root_cookie), options()).unwrap();
            near.attach().unwrap();
            let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
            near.get(b.into(), "Count", &[]).unwrap();
            if std::env::var("EXP_NOCUT").is_err() {
                cut_off(&other, b_cookie);
            }
            std::thread::sleep(Duration::from_millis(delay));
            let r = near.submit("raw", move |worker, _| {
                let d = worker.target(b.into())?;
                invoke::dispid(&d, "Count", Access::Get, 0)
            });
            let code = r.err().and_then(|e| e.hresult()).unwrap_or(0);
            drop(near);
            revoke_all(&far, vec![b_in_far, root_cookie]);
            code
        };
        *tally.entry(format!("{code:#010X}")).or_default() += 1;
        revoke(&other, b_cookie);
    }
    eprintln!("EXP mode={mode} delay={delay} n={n} {tally:?}");
}

fn dictionary_connector() -> impl Fn() -> Result<IDispatch, AutomationError> + Send + 'static {
    || create("Scripting.Dictionary")
}

#[test]
#[ignore = "experiment"]
fn zz_experiment_chain() {
    let server = busy_server();
    let other = dictionary();
    let b_cookie = share_root(&other);
    let b_in_far = far_add(&server.far, "b", move || proxy(b_cookie));
    let near = near(&server, Duration::from_millis(1500));
    let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
    near.get(b.into(), "Count", &[]).unwrap();
    server.rejections.arm(-1, LATER);
    let r = near.get(b.into(), "Count", &[]);
    let refused_b = server.rejections.count();
    let r2 = near.get(Target::Root, "Count", &[]);
    let refused_root = server.rejections.count();
    server.rejections.disarm();
    eprintln!(
        "EXP chain: b={r:?} refusals_after_b={refused_b} root={r2:?} refusals_after_root={refused_root}"
    );
    drop(near);
    revoke_all(&server.far, vec![b_in_far]);
    revoke(&other, b_cookie);
}

/// Background marshaling churn in this process: threads that register, unmarshal from another
/// apartment and revoke fresh dictionaries until `stop`.
fn zz_churn(threads: usize, stop: Arc<AtomicBool>) -> Vec<std::thread::JoinHandle<()>> {
    (0..threads)
        .map(|_| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let owner = dictionary();
                let user = dictionary();
                while !stop.load(Ordering::SeqCst) {
                    let cookie = owner
                        .submit("make", |_, _| share(&create("Scripting.Dictionary")?))
                        .unwrap();
                    let _ = user.submit("use", move |_, _| {
                        let p = proxy(cookie)?;
                        invoke::dispid(&p, "Count", Access::Get, 0)?;
                        Ok(())
                    });
                    revoke(&owner, cookie);
                }
            })
        })
        .collect()
}

#[test]
#[ignore = "experiment"]
fn zz_experiment_churn() {
    let threads: usize =
        std::env::var("EXP_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    let stop = Arc::new(AtomicBool::new(false));
    let churn = zz_churn(threads, Arc::clone(&stop));
    zz_experiment_cut_off_codes();
    stop.store(true, Ordering::SeqCst);
    for t in churn {
        t.join().unwrap();
    }
}

#[test]
#[ignore = "experiment"]
fn zz_experiment_conversion_churn() {
    let n: usize = std::env::var("EXP_N").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
    let stop = Arc::new(AtomicBool::new(false));
    let churn = marshal_churn(8, &stop);
    let mut fails = [0usize; 2];
    for _ in 0..n {
        if std::panic::catch_unwind(a_disconnect_during_conversion_on_a_handle_is_object_gone)
            .is_err()
        {
            fails[0] += 1;
        }
        if std::panic::catch_unwind(a_disconnect_during_conversion_drops_the_session).is_err() {
            fails[1] += 1;
        }
    }
    stop.store(true, Ordering::SeqCst);
    for t in churn {
        t.join().unwrap();
    }
    eprintln!("EXP conversion n={n} on_handle_fails={} drops_session_fails={}", fails[0], fails[1]);
}
// EXPERIMENT-END
