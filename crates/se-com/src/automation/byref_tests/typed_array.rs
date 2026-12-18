// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Value::TypedArray`]: a plain (not by-reference) `VT_ARRAY | <element>` argument, built
//! with the crate's own conversion and read back, and sent through `call`, `get` and
//! `call_by_ref` to `Filler`, whose `Types` answers the `VARTYPE` each argument arrived with.

use super::*;

fn typed(element: ByRefElement, items: Vec<Value>) -> Value {
    Value::TypedArray { element, items }
}

/// The variant `value` is sent as, with its `VARTYPE` and the items it reads back as.
fn sent(value: &Value) -> Result<(u16, Vec<Value>), AutomationError> {
    let none = |handle: Handle| Err(AutomationError::StaleHandle { handle });
    let v = variant::to_variant(value, &mut Budget::new(), &none, "test")?;
    let Raw::Array(items) = variant::from_variant(v.get(), &mut Budget::new(), "test").unwrap()
    else {
        panic!("not an array")
    };
    let plain = |item: Raw| match item {
        Raw::Plain(value) => value,
        _ => panic!("not a plain value"),
    };
    Ok((variant::vartype(v.get()), items.into_iter().map(plain).collect()))
}

#[test]
fn typed_arrays_are_sent_with_their_element_type_and_items_intact() {
    let cases = [
        (
            typed(ByRefElement::F64, vec![Value::Float(0.5), Value::Int(2)]),
            VT_ARRAY.0 | VT_R8.0,
            vec![Value::Float(0.5), Value::Float(2.0)],
        ),
        (
            typed(ByRefElement::I32, vec![Value::Int(-1), Value::Int(7)]),
            VT_ARRAY.0 | VT_I4.0,
            vec![Value::Int(-1), Value::Int(7)],
        ),
        (
            typed(ByRefElement::Str, vec![Value::Str("a".to_owned()), Value::Str(String::new())]),
            VT_ARRAY.0 | VT_BSTR.0,
            vec![Value::Str("a".to_owned()), Value::Str(String::new())],
        ),
        (
            typed(ByRefElement::Bool, vec![Value::Bool(true), Value::Bool(false)]),
            VT_ARRAY.0 | VT_BOOL.0,
            vec![Value::Bool(true), Value::Bool(false)],
        ),
        (typed(ByRefElement::F64, Vec::new()), VT_ARRAY.0 | VT_R8.0, Vec::new()),
    ];
    for (value, vartype, items) in cases {
        assert_eq!(sent(&value).unwrap(), (vartype, items), "{value:?}");
    }
}

#[test]
fn items_that_do_not_fit_are_refused_before_anything_is_sent() {
    let text = typed(ByRefElement::F64, vec![Value::Float(1.0), Value::Str("1".to_owned())]);
    let err = sent(&text).unwrap_err();
    // The type named is the array's own: no `VT_BYREF`.
    let expected = VT_ARRAY.0 | VT_R8.0;
    assert!(
        matches!(err, AutomationError::UnsupportedType { vartype, .. } if vartype == expected),
        "{err:?}"
    );
    let number = typed(ByRefElement::I32, vec![Value::Float(1.5)]);
    assert!(matches!(sent(&number).unwrap_err(), AutomationError::UnsupportedType { .. }));
    let large = typed(ByRefElement::I32, vec![Value::Int(i64::MAX)]);
    assert!(matches!(sent(&large).unwrap_err(), AutomationError::OutOfRange { .. }));
    let nested = Value::Array(vec![typed(ByRefElement::F64, Vec::new())]);
    assert!(matches!(sent(&nested).unwrap_err(), AutomationError::UnsupportedType { .. }));
}

#[test]
fn a_session_sends_typed_arrays_in_calls_gets_and_by_reference_calls() {
    let tally = Arc::new(Tally::default());
    let se = session(&tally, 16);
    let args = [
        typed(ByRefElement::F64, vec![Value::Float(1.0)]),
        typed(ByRefElement::I32, Vec::new()),
        typed(ByRefElement::Str, vec![Value::Str("x".to_owned())]),
        typed(ByRefElement::Bool, vec![Value::Bool(true)]),
    ];
    let types = Value::Str("0x2005 0x2003 0x2008 0x200b".to_owned());
    assert_eq!(se.call(Target::Root, "Types", &args).unwrap(), types);
    assert_eq!(se.get(Target::Root, "Types", &args).unwrap(), types);
    let mixed = [Argument::Value(args[0].clone()), out(ByRefElement::F64)];
    let answer = se.call_by_ref(Target::Root, "Types", &mixed).unwrap();
    assert_eq!(answer.value, Value::Str("0x2005 0x4005".to_owned()));
    let bad = [typed(ByRefElement::F64, vec![Value::Str("x".to_owned())])];
    let invoked = tally.invoked.load(Ordering::SeqCst);
    assert!(se.call(Target::Root, "Types", &bad).is_err());
    assert_eq!(tally.invoked.load(Ordering::SeqCst), invoked, "nothing was sent");
    drop(se);
    assert_eq!(tally.live(), 0);
}
