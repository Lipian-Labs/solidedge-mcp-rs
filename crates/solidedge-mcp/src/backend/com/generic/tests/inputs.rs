// SPDX-License-Identifier: MIT OR Apache-2.0
//! Input arrays of objects, input arrays of plain values and inputs written with one pointer on
//! the scripted double: what reaches it, and the handles in an array checked like single handle
//! arguments. Every name is invented.

use super::*;
use crate::backend::generic::InputArray;

/// The handle the fake minted `slot`-th.
fn minted(slot: u32) -> Handle {
    format!("obj-1-1-{slot}-1").parse().unwrap()
}

/// A call of `Item` on the kept `Documents` (slot 1) with `args`, checked by a check that
/// answers `planned`.
fn item(
    fake: &Fake,
    kept: &mut Kept,
    (args, planned): (Vec<GenericArg>, &CallPlan),
) -> GenericOutcome {
    let mut asked = request(CallKind::Call, GenericTarget::Handle(handle_text(1)), "Item");
    asked.args = args;
    let check = |_: &ObjectType| Ok(planned.clone());
    run_with(fake, kept, Ask { request: &asked, check: &check }).0.unwrap()
}

/// A fake and the handles it keeps after two gets of `Documents` (slots 1 and 2).
fn two_kept() -> (Fake, Kept) {
    let fake = Fake::default();
    let mut kept = Kept::default();
    run(&fake, &mut kept, &app_get("Documents"));
    run(&fake, &mut kept, &app_get("Documents"));
    fake.plain.lock().unwrap().clear();
    (fake, kept)
}

fn objects(slots: &[u32]) -> GenericArg {
    GenericArg::ObjectArray(slots.iter().map(|slot| handle_text(*slot)).collect())
}

#[test]
fn an_array_of_objects_reaches_the_session_as_one() {
    let (fake, mut kept) = two_kept();
    let planned = CallPlan { object_arrays: vec![0], ..CallPlan::default() };
    let outcome = item(&fake, &mut kept, (vec![objects(&[1, 2])], &planned));
    assert!(matches!(outcome, GenericOutcome::Answered(_)), "{outcome:?}");
    let empty = item(&fake, &mut kept, (vec![GenericArg::Array(Vec::new())], &planned));
    assert!(matches!(empty, GenericOutcome::Answered(_)), "{empty:?}");
    // Without the plan naming it, an empty array stays a plain one.
    let none = CallPlan::default();
    let plain = item(&fake, &mut kept, (vec![GenericArg::Array(Vec::new())], &none));
    assert!(matches!(plain, GenericOutcome::Answered(_)), "{plain:?}");
    assert_eq!(
        *fake.plain.lock().unwrap(),
        [
            vec![Value::ObjectArray(vec![minted(1), minted(2)])],
            vec![Value::ObjectArray(Vec::new())],
            vec![Value::Array(Vec::new())],
        ]
    );
    assert!(fake.by_ref.lock().unwrap().is_empty());
}

#[test]
fn an_input_written_with_a_pointer_reaches_the_session_as_the_plain_value() {
    let (fake, mut kept) = two_kept();
    let args = vec![GenericArg::Scalar(Scalar::Number(0.5)), GenericArg::Scalar(Scalar::Int(1))];
    let outcome = item(&fake, &mut kept, (args, &CallPlan::default()));
    assert!(matches!(outcome, GenericOutcome::Answered(_)), "{outcome:?}");
    assert_eq!(*fake.plain.lock().unwrap(), [vec![Value::Float(0.5), Value::Int(1)]]);
    assert!(fake.by_ref.lock().unwrap().is_empty());
}

#[test]
fn handles_in_an_array_are_checked_before_anything_is_sent() {
    let (fake, mut kept) = two_kept();
    let planned = CallPlan { object_arrays: vec![1], ..CallPlan::default() };
    let unknown = vec![GenericArg::Scalar(Scalar::Int(1)), objects(&[2, 9])];
    assert_eq!(
        item(&fake, &mut kept, (unknown, &planned)),
        GenericOutcome::Refused(GenericRefusal::UnknownHandle {
            handle: handle_text(9),
            place: HandlePlace::Argument(1),
        })
    );
    let released = give_back(&fake, &mut kept, &ReleaseRequest::Handles(vec![handle_text(2)]));
    assert_eq!(released, ReleaseOutcome::Released { released: 1, kept: 1 });
    let stale = vec![GenericArg::Scalar(Scalar::Int(1)), objects(&[2])];
    assert_eq!(
        item(&fake, &mut kept, (stale, &planned)),
        GenericOutcome::Refused(GenericRefusal::StaleHandle { handle: handle_text(2) })
    );
    assert!(fake.plain.lock().unwrap().is_empty(), "nothing was sent");
}

#[test]
fn an_in_out_array_of_objects_starts_with_the_objects_given() {
    let (fake, mut kept) = two_kept();
    let planned = plan(&[(0, "Faces", ByRefElement::Object, true)]);
    let outcome = run_planned(&fake, &mut kept, ("Faces", vec![objects(&[1, 2])], &planned));
    assert!(matches!(outcome, GenericOutcome::Answered(_)), "{outcome:?}");
    let start = Value::Array(vec![Value::Object(minted(1)), Value::Object(minted(2))]);
    let sent = fake.by_ref.lock().unwrap().clone();
    assert_eq!(sent, [vec![byref(ByRefElement::Object, true, Some(start))]]);
}

#[test]
fn an_array_of_plain_values_the_plan_names_reaches_the_session_typed() {
    let (fake, mut kept) = two_kept();
    let element = ByRefElement::F64;
    let planned = CallPlan {
        typed_arrays: vec![InputArray { position: 0, element }],
        ..CallPlan::default()
    };
    let numbers = GenericArg::Array(vec![Scalar::Int(1), Scalar::Number(2.5)]);
    for args in [vec![numbers.clone()], vec![GenericArg::Array(Vec::new())]] {
        let outcome = item(&fake, &mut kept, (args, &planned));
        assert!(matches!(outcome, GenericOutcome::Answered(_)), "{outcome:?}");
    }
    // Without the plan naming it (an array of VARIANT), it stays an array of variants.
    let outcome = item(&fake, &mut kept, (vec![numbers], &CallPlan::default()));
    assert!(matches!(outcome, GenericOutcome::Answered(_)), "{outcome:?}");
    let items = vec![Value::Int(1), Value::Float(2.5)];
    assert_eq!(
        *fake.plain.lock().unwrap(),
        [
            vec![Value::TypedArray { element, items: items.clone() }],
            vec![Value::TypedArray { element, items: Vec::new() }],
            vec![Value::Array(items)],
        ]
    );
}
