// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Value::ObjectArray`]: a typed `VT_ARRAY | VT_DISPATCH` argument, built from in-process
//! `Scripting.Dictionary` objects (no Solid Edge needed). Kept apart from `tests.rs`.

use std::time::Duration;

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSIDFromProgID, CoCreateInstance, IDispatch,
};
use windows::Win32::System::Variant::{VT_ARRAY, VT_DISPATCH};
use windows::core::{HSTRING, Interface};

use super::variant::{self, Budget, Raw};
use super::*;
use crate::typelib::com::ComApartment;

fn create(prog_id: &str) -> IDispatch {
    let name = HSTRING::from(prog_id);
    // SAFETY: `name` is a live NUL-terminated wide string; the call only reads the registry.
    let clsid = unsafe { CLSIDFromProgID(&name) }.unwrap();
    // SAFETY: `clsid` is a live local; the returned interface is owned. In-process only.
    unsafe { CoCreateInstance(&raw const clsid, None, CLSCTX_INPROC_SERVER) }.unwrap()
}

/// The object's reference count, read by one `AddRef` and one `Release`.
fn refs(object: &IDispatch) -> u32 {
    let raw = object.as_raw();
    // SAFETY: `object` is a live interface; the AddRef is balanced by the Release right after.
    unsafe {
        (Interface::vtable(object).base__.AddRef)(raw);
        (Interface::vtable(object).base__.Release)(raw)
    }
}

#[test]
fn object_arrays_are_typed_dispatch_arrays_holding_their_own_references() {
    let _apartment = ComApartment::enter().unwrap();
    let first = create("Scripting.Dictionary");
    let second = create("Scripting.Dictionary");
    let handles: Vec<Handle> =
        (0..3).map(|slot| Handle { session: 9, epoch: 1, slot, generation: 1 }).collect();
    let objects = [first.clone(), second.clone(), first.clone()];
    let (first_refs, second_refs) = (refs(&first), refs(&second));
    let resolve = |h: Handle| {
        usize::try_from(h.slot)
            .ok()
            .and_then(|at| objects.get(at).cloned())
            .ok_or(AutomationError::StaleHandle { handle: h })
    };
    let value = Value::ObjectArray(handles);
    let v = variant::to_variant(&value, &mut Budget::new(), &resolve, "test").unwrap();
    assert_eq!(variant::vartype(v.get()), VT_ARRAY.0 | VT_DISPATCH.0);
    // The array holds one reference per element.
    assert_eq!(refs(&first), first_refs.checked_add(2).unwrap());
    assert_eq!(refs(&second), second_refs.checked_add(1).unwrap());
    // Read back: three objects, in order, the very interfaces put in.
    let Raw::Array(items) = variant::from_variant(v.get(), &mut Budget::new(), "test").unwrap()
    else {
        panic!("not an array")
    };
    let raws: Vec<_> = items
        .iter()
        .map(|item| match item {
            Raw::Object(d) => d.as_raw(),
            _ => panic!("not an object"),
        })
        .collect();
    assert_eq!(raws, [first.as_raw(), second.as_raw(), first.as_raw()]);
    drop(items);
    drop(v);
    // Clearing the variant gave every element's reference back.
    assert_eq!((refs(&first), refs(&second)), (first_refs, second_refs));
}

#[test]
fn empty_object_arrays_and_bad_elements() {
    let _apartment = ComApartment::enter().unwrap();
    let none = |h: Handle| Err(AutomationError::StaleHandle { handle: h });
    let v = variant::to_variant(&Value::ObjectArray(Vec::new()), &mut Budget::new(), &none, "t")
        .unwrap();
    assert_eq!(variant::vartype(v.get()), VT_ARRAY.0 | VT_DISPATCH.0);
    let Raw::Array(items) = variant::from_variant(v.get(), &mut Budget::new(), "t").unwrap() else {
        panic!("not an array")
    };
    assert!(items.is_empty());
    // A handle that resolves to nothing fails the whole argument (the array is cleared).
    let stale = Handle { session: 1, epoch: 1, slot: 0, generation: 1 };
    let err = variant::to_variant(&Value::ObjectArray(vec![stale]), &mut Budget::new(), &none, "t")
        .err()
        .unwrap();
    assert!(matches!(err, AutomationError::StaleHandle { .. }), "{err:?}");
    // Not allowed inside a variant array.
    let nested = Value::Array(vec![Value::ObjectArray(Vec::new())]);
    let err = variant::to_variant(&nested, &mut Budget::new(), &none, "t").err().unwrap();
    assert!(matches!(err, AutomationError::UnsupportedType { .. }), "{err:?}");
}

#[test]
fn a_session_sends_object_arrays_and_refuses_them_in_puts() {
    let dictionary = Session::start(
        || Ok(create("Scripting.Dictionary")),
        SessionOptions::default().with_call_timeout(Duration::from_secs(30)),
    )
    .unwrap();
    // An empty typed array crosses to the server: the dictionary stores it and gives it back
    // (as a plain array, which is how results always come back).
    dictionary
        .call(Target::Root, "Add", &[Value::Str("k".into()), Value::ObjectArray(vec![])])
        .unwrap();
    let back = dictionary.get(Target::Root, "Item", &[Value::Str("k".into())]).unwrap();
    assert_eq!(back, Value::Array(Vec::new()));
    // A put holding objects is refused before the worker sees it.
    let err = dictionary
        .put(Target::Root, "Item", &[Value::Str("k".into())], Value::ObjectArray(vec![]))
        .unwrap_err();
    assert!(matches!(err, AutomationError::ObjectPutRefused { .. }), "{err:?}");
    // A handle of another session is stale, never another object.
    let foreign = Handle { session: u32::MAX, epoch: 1, slot: 0, generation: 1 };
    let err = dictionary
        .call(Target::Root, "Add", &[Value::Str("j".into()), Value::ObjectArray(vec![foreign])])
        .unwrap_err();
    assert!(matches!(err, AutomationError::StaleHandle { .. }), "{err:?}");
}
