// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Session::call_by_ref`] against `Filler`, a test double whose methods write their
//! by-reference arguments as a server does (the old value freed, a new one put in its place) and
//! count the objects they make, so every release shows. No Solid Edge needed; kept apart from
//! `tests.rs`.
//!
//! `Filler`'s members: `Types` answers the `VARTYPE` of every argument it got, in the caller's
//! order, and writes nothing; `Fill` writes every by-reference argument (a number plus a step, a
//! boolean flipped, a string in angle brackets, a new object, `1.5` in a variant, a double array
//! doubled or `[1, 2, 3]` when empty, two new objects in an object array; other arrays are left
//! alone) and answers how many arguments it got; `FillThenFail` writes the same, then fails
//! with a type mismatch naming its last argument.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{
    DISP_E_MEMBERNOTFOUND, DISP_E_TYPEMISMATCH, DISP_E_UNKNOWNNAME, E_NOTIMPL, VARIANT_BOOL,
};
use windows::Win32::System::Com::{
    DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl, ITypeInfo, SAFEARRAY,
};
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_BYREF, VT_DISPATCH, VT_I2, VT_I4, VT_R4,
    VT_R8, VT_UI1, VT_UI4, VT_VARIANT,
};
use windows::core::{BSTR, GUID, Interface, PCWSTR, implement};

use super::variant::{self, Budget, Raw, header_mut};
use super::*;

/// What a `Filler` and its children did.
#[derive(Default)]
struct Tally {
    created: AtomicUsize,
    dropped: AtomicUsize,
    invoked: AtomicUsize,
}

impl Tally {
    /// How many `Filler`s are alive.
    fn live(&self) -> usize {
        let created = self.created.load(Ordering::SeqCst);
        created.checked_sub(self.dropped.load(Ordering::SeqCst)).unwrap()
    }
}

#[implement(IDispatch)]
struct Filler {
    tally: Arc<Tally>,
}

impl Filler {
    fn make(tally: &Arc<Tally>) -> IDispatch {
        tally.created.fetch_add(1, Ordering::SeqCst);
        Filler { tally: Arc::clone(tally) }.into()
    }
}

impl Drop for Filler {
    fn drop(&mut self) {
        self.tally.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

const MEMBERS: [(&str, i32); 3] = [("Types", 1), ("Fill", 2), ("FillThenFail", 3)];

fn plain_variant(value: &Value) -> VARIANT {
    let fail = |_| Err(AutomationError::WorkerGone);
    variant::to_variant(value, &mut Budget::new(), &fail, "filler").unwrap().into_raw()
}

/// The doubles of a `VT_ARRAY | VT_R8` array (a null one has none), read with the crate's own
/// conversion through a view that is never cleared.
fn doubles(psa: *mut SAFEARRAY) -> Vec<f64> {
    let mut view = ManuallyDrop::new(VARIANT::default());
    header_mut(&mut view).vt = VARENUM(VT_ARRAY.0 | VT_R8.0);
    header_mut(&mut view).Anonymous.parray = psa;
    let Raw::Array(items) = variant::from_variant(&view, &mut Budget::new(), "filler").unwrap()
    else {
        panic!("not an array")
    };
    let number = |item: Raw| match item {
        Raw::Plain(Value::Float(f)) => f,
        _ => panic!("not a double"),
    };
    items.into_iter().map(number).collect()
}

/// A new array of `vt` holding `items`, each put with `put`; the caller takes it over.
fn new_array<T>(vt: VARENUM, items: &[T], put: impl Fn(&T) -> *const c_void) -> *mut SAFEARRAY {
    let count = u32::try_from(items.len()).unwrap();
    // SAFETY: a new one-dimensional array; the caller takes ownership of it.
    let psa = unsafe { SafeArrayCreateVector(vt, 0, count) };
    for (index, item) in items.iter().enumerate() {
        let index = i32::try_from(index).unwrap();
        // SAFETY: `index` is within the bounds; the element is copied (an object `AddRef`ed).
        unsafe { SafeArrayPutElement(psa, &raw const index, put(item)) }.unwrap();
    }
    psa
}

/// Puts `new` where a by-reference array argument points, destroying the old array.
fn replace_array(slot: *mut *mut SAFEARRAY, new: *mut SAFEARRAY) {
    // SAFETY: `slot` is the caller's live array pointer, which a callee may replace; the old
    // array is the caller's to give up, and the new one is the caller's from now on.
    unsafe {
        let old = *slot;
        *slot = new;
        if !old.is_null() {
            SafeArrayDestroy(old).unwrap();
        }
    }
}

/// Writes a by-reference array argument: doubles doubled (or `[1, 2, 3]` for none), two new
/// objects for an object array; any other array is left alone.
#[allow(clippy::arithmetic_side_effects)]
fn fill_array(base: VARENUM, p: *mut c_void, tally: &Arc<Tally>) {
    if base.0 == VT_ARRAY.0 | VT_R8.0 {
        // SAFETY: `p` points at the caller's live array pointer.
        let old = doubles(unsafe { *p.cast::<*mut SAFEARRAY>() });
        let new: Vec<f64> = old.iter().map(|x| x * 2.0).collect();
        let new = if new.is_empty() { vec![1.0, 2.0, 3.0] } else { new };
        replace_array(p.cast(), new_array(VT_R8, &new, |x| (x as *const f64).cast()));
    } else if base.0 == VT_ARRAY.0 | VT_DISPATCH.0 {
        let children = [Filler::make(tally), Filler::make(tally)];
        let new = new_array(VT_DISPATCH, &children, |child| child.as_raw().cast_const());
        replace_array(p.cast(), new);
    }
}

/// Writes one by-reference argument as a server does; a plain argument is left alone.
#[allow(clippy::arithmetic_side_effects)]
fn fill(arg: &mut VARIANT, tally: &Arc<Tally>) {
    let vt = variant::vartype(arg);
    if vt & VT_BYREF.0 == 0 {
        return;
    }
    // SAFETY: every by-reference payload is one pointer, read as plain bits.
    let p = unsafe { header_mut(arg).Anonymous.byref };
    let base = VARENUM(vt & !VT_BYREF.0);
    // SAFETY (each block below): `p` points at a live value of the type `vt` names, which the
    // caller owns and lets this callee replace; an assignment drops (frees) the old value.
    match base {
        VT_R8 => unsafe { *p.cast::<f64>() += 0.5 },
        VT_R4 => unsafe { *p.cast::<f32>() += 0.25 },
        VT_I4 => unsafe { *p.cast::<i32>() = (*p.cast::<i32>()).wrapping_add(1) },
        VT_UI4 => unsafe { *p.cast::<u32>() = (*p.cast::<u32>()).wrapping_add(2) },
        VT_I2 => unsafe { *p.cast::<i16>() = (*p.cast::<i16>()).wrapping_add(3) },
        VT_UI1 => unsafe { *p.cast::<u8>() = (*p.cast::<u8>()).wrapping_add(4) },
        VT_BOOL => unsafe {
            let flag = p.cast::<VARIANT_BOOL>();
            *flag = VARIANT_BOOL(!(*flag).0);
        },
        VT_BSTR => unsafe {
            let old = String::from_utf16_lossy(&*p.cast::<BSTR>());
            *p.cast::<BSTR>() = BSTR::from(format!("<{old}>"));
        },
        VT_DISPATCH => unsafe { *p.cast::<Option<IDispatch>>() = Some(Filler::make(tally)) },
        VT_VARIANT => unsafe { *p.cast::<VARIANT>() = plain_variant(&Value::Float(1.5)) },
        other => fill_array(other, p, tally),
    }
}

impl IDispatch_Impl for Filler_Impl {
    fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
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
        _: DISPATCH_FLAGS,
        params: *const DISPPARAMS,
        result: *mut VARIANT,
        _: *mut EXCEPINFO,
        arg_err: *mut u32,
    ) -> windows::core::Result<()> {
        self.tally.invoked.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the caller passes valid parameters for the whole call.
        let params = unsafe { &*params };
        let count = usize::try_from(params.cArgs).unwrap();
        let args: &mut [VARIANT] = if count == 0 {
            &mut []
        } else {
            // SAFETY: `rgvarg` holds `cArgs` live variants, the caller's first argument last.
            unsafe { std::slice::from_raw_parts_mut(params.rgvarg, count) }
        };
        let answer = match id {
            1 => {
                let types: Vec<String> =
                    args.iter().rev().map(|a| format!("{:#06x}", variant::vartype(a))).collect();
                Value::Str(types.join(" "))
            }
            2 | 3 => {
                args.iter_mut().for_each(|arg| fill(arg, &self.tally));
                if id == 3 {
                    // Names `rgvarg[0]`, the caller's last argument.
                    // SAFETY: the caller passes a live `u32`.
                    unsafe { *arg_err = 0 };
                    return Err(DISP_E_TYPEMISMATCH.into());
                }
                Value::Int(i64::try_from(count).unwrap())
            }
            _ => return Err(DISP_E_MEMBERNOTFOUND.into()),
        };
        // SAFETY: the caller's result slot is `VT_EMPTY` and takes ownership of the variant.
        unsafe { result.write(plain_variant(&answer)) };
        Ok(())
    }
}

/// A session whose root is a fresh `Filler`, holding at most `max_handles` handles.
fn session(tally: &Arc<Tally>, max_handles: usize) -> Session {
    let tally = Arc::clone(tally);
    let options = SessionOptions::default()
        .with_call_timeout(Duration::from_secs(30))
        .with_max_handles(max_handles);
    Session::start(move || Ok(Filler::make(&tally)), options).unwrap()
}

fn kind(element: ByRefElement, array: bool) -> ByRefKind {
    ByRefKind { element, array }
}

/// An output with no start value.
fn out(element: ByRefElement) -> Argument {
    Argument::ByRef(ByRef { kind: kind(element, false), start: None })
}

/// An array output with no start value.
fn out_array(element: ByRefElement) -> Argument {
    Argument::ByRef(ByRef { kind: kind(element, true), start: None })
}

/// A by-reference argument with a start value.
fn start(element: ByRefElement, array: bool, value: Value) -> Argument {
    Argument::ByRef(ByRef { kind: kind(element, array), start: Some(value) })
}

/// Every scalar kind, in a fixed order.
const SCALARS: [ByRefElement; 10] = [
    ByRefElement::F64,
    ByRefElement::F32,
    ByRefElement::I32,
    ByRefElement::U32,
    ByRefElement::I16,
    ByRefElement::U8,
    ByRefElement::Bool,
    ByRefElement::Str,
    ByRefElement::Object,
    ByRefElement::Variant,
];

#[test]
fn each_kind_is_sent_with_its_own_type_and_starts_from_zero() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    let mut args = vec![Argument::Value(Value::Int(7))];
    args.extend(SCALARS.iter().map(|e| out(*e)));
    args.extend([out_array(ByRefElement::F64), out_array(ByRefElement::Object)]);
    let answer = se.call_by_ref(Target::Root, "Types", &args).unwrap();
    assert_eq!(
        answer.value,
        Value::Str(
            "0x0003 0x4005 0x4004 0x4003 0x4013 0x4002 0x4011 0x400b 0x4008 0x4009 0x400c \
             0x6005 0x6009"
                .to_owned()
        )
    );
    let expected = vec![
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Int(0),
        Value::Int(0),
        Value::Int(0),
        Value::Int(0),
        Value::Bool(false),
        Value::Str(String::new()),
        Value::Nothing,
        Value::Empty,
        Value::Array(Vec::new()),
        Value::Array(Vec::new()),
    ];
    assert_eq!(answer.outputs, expected, "one output per by-reference argument, in order");
    drop(se);
    assert_eq!(tally.live(), 0);
}

#[test]
fn outputs_come_back_from_every_kind() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    let args: Vec<Argument> = SCALARS.iter().map(|e| out(*e)).collect();
    let answer = se.call_by_ref(Target::Root, "Fill", &args).unwrap();
    assert_eq!(answer.value, Value::Int(10));
    let child = answer.outputs[8].as_handle().expect("an object output is a handle");
    let expected = vec![
        Value::Float(0.5),
        Value::Float(0.25),
        Value::Int(1),
        Value::Int(2),
        Value::Int(3),
        Value::Int(4),
        Value::Bool(true),
        Value::Str("<>".to_owned()),
        Value::Object(child),
        Value::Float(1.5),
    ];
    assert_eq!(answer.outputs, expected);
    // The root and the one child; the child is in the handle table.
    assert_eq!(tally.live(), 2);
    assert_eq!(se.status().unwrap().live_handles, 1);
    se.release(child).unwrap();
    assert_eq!(tally.live(), 1);
    drop(se);
    assert_eq!(tally.live(), 0);
}

#[test]
fn start_values_go_in() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    let floats = |items: &[f64]| Value::Array(items.iter().map(|f| Value::Float(*f)).collect());
    let ints = |items: &[i64]| Value::Array(items.iter().map(|n| Value::Int(*n)).collect());
    let texts = Value::Array(vec![Value::Str("x".to_owned()), Value::Str("y".to_owned())]);
    let args = vec![
        start(ByRefElement::F64, false, Value::Int(2)),
        start(ByRefElement::F32, false, Value::Float(1.0)),
        start(ByRefElement::I32, false, Value::Int(41)),
        start(ByRefElement::Bool, false, Value::Bool(true)),
        start(ByRefElement::Str, false, Value::Str("a".to_owned())),
        start(ByRefElement::Variant, false, Value::Str("freed".to_owned())),
        start(ByRefElement::F64, true, floats(&[1.0, 2.5])),
        start(ByRefElement::I32, true, ints(&[5, 6])),
        start(ByRefElement::U8, true, ints(&[1, 255])),
        start(ByRefElement::Str, true, texts.clone()),
        start(ByRefElement::Bool, true, Value::Array(vec![Value::Bool(true)])),
    ];
    let answer = se.call_by_ref(Target::Root, "Fill", &args).unwrap();
    let expected = vec![
        Value::Float(2.5),
        Value::Float(1.25),
        Value::Int(42),
        Value::Bool(false),
        Value::Str("<a>".to_owned()),
        Value::Float(1.5),
        floats(&[2.0, 5.0]),
        ints(&[5, 6]),
        ints(&[1, 255]),
        texts,
        Value::Array(vec![Value::Bool(true)]),
    ];
    assert_eq!(answer.outputs, expected);
    // An empty start array is enough: the server answers a new one.
    let answer = se.call_by_ref(Target::Root, "Fill", &[out_array(ByRefElement::F64)]).unwrap();
    assert_eq!(answer.outputs, vec![floats(&[1.0, 2.0, 3.0])]);
    drop(se);
    assert_eq!(tally.live(), 0);
}

#[test]
fn objects_go_in_and_come_out_as_handles() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    let first = se.call_by_ref(Target::Root, "Fill", &[out(ByRefElement::Object)]).unwrap();
    let first = first.outputs[0].as_handle().unwrap();
    // An object start: the server replaces it, the handle given keeps its own object.
    let args = [start(ByRefElement::Object, false, Value::Object(first))];
    let second = se.call_by_ref(Target::Root, "Fill", &args).unwrap();
    let second = second.outputs[0].as_handle().unwrap();
    assert_ne!(first, second);
    assert_eq!((tally.live(), se.status().unwrap().live_handles), (3, 2));
    // An object array comes back as an array of handles.
    let array = se.call_by_ref(Target::Root, "Fill", &[out_array(ByRefElement::Object)]).unwrap();
    let Value::Array(items) = &array.outputs[0] else { panic!("{array:?}") };
    assert_eq!(items.len(), 2);
    assert!(items.iter().all(|item| item.as_handle().is_some()), "{items:?}");
    assert_eq!((tally.live(), se.status().unwrap().live_handles), (5, 4));
    se.release_all().unwrap();
    assert_eq!(tally.live(), 1);
    drop(se);
    assert_eq!(tally.live(), 0);
}

#[test]
fn a_failed_call_frees_everything_the_server_wrote() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    let args = [
        out(ByRefElement::Object),
        out_array(ByRefElement::Object),
        start(ByRefElement::Str, false, Value::Str("start".to_owned())),
        out_array(ByRefElement::F64),
    ];
    let err = se.call_by_ref(Target::Root, "FillThenFail", &args).unwrap_err();
    assert!(
        matches!(err, AutomationError::TypeMismatch { argument: Some(3), .. }),
        "the last argument is named in the caller's order: {err:?}"
    );
    // Three objects were written into the slots, and all went with them: only the root lives.
    assert_eq!(tally.created.load(Ordering::SeqCst), 4);
    assert_eq!((tally.live(), se.status().unwrap().live_handles), (1, 0));
    drop(se);
    assert_eq!(tally.live(), 0);
}

#[test]
fn outputs_that_do_not_fit_the_table_are_released() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 1);
    let err = se.call_by_ref(Target::Root, "Fill", &[out_array(ByRefElement::Object)]).unwrap_err();
    assert!(matches!(err, AutomationError::HandleTableFull { limit: 1 }), "{err:?}");
    assert_eq!((tally.live(), se.status().unwrap().live_handles), (1, 0));
}

#[test]
fn start_values_of_another_type_are_refused_before_anything_is_sent() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    se.attach().unwrap();
    let nested = Value::Array(vec![Value::Array(Vec::new())]);
    let cases = [
        start(ByRefElement::F64, false, Value::Str("1".to_owned())),
        start(ByRefElement::Object, false, Value::Int(1)),
        start(ByRefElement::F64, true, Value::Float(1.0)),
        start(ByRefElement::Variant, true, nested),
        start(ByRefElement::Bool, false, Value::Int(1)),
    ];
    for arg in cases {
        let err = se.call_by_ref(Target::Root, "Fill", std::slice::from_ref(&arg)).unwrap_err();
        assert!(matches!(err, AutomationError::UnsupportedType { .. }), "{arg:?}: {err:?}");
    }
    for arg in [
        start(ByRefElement::I16, false, Value::Int(70_000)),
        start(ByRefElement::U32, false, Value::Int(-1)),
        start(ByRefElement::U8, true, Value::Array(vec![Value::Int(256)])),
    ] {
        let err = se.call_by_ref(Target::Root, "Fill", std::slice::from_ref(&arg)).unwrap_err();
        assert!(matches!(err, AutomationError::OutOfRange { .. }), "{arg:?}: {err:?}");
    }
    assert_eq!(tally.invoked.load(Ordering::SeqCst), 0, "nothing was sent");
    let byref = kind(ByRefElement::F64, false).sent_vartype();
    assert_eq!(byref, VT_BYREF.0 | VT_R8.0);
}

mod typed_array;
