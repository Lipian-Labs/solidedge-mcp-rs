// SPDX-License-Identifier: MIT OR Apache-2.0
//! The suppressed occurrences against the scripted model: the document's
//! `GetSuppressedComponents` answers with the fake's [`Hidden`] components, minted as `sup:N`
//! objects that must all be released by the time a read returns. Every name is invented.

use std::time::Duration;

use se_com::automation::{Argument, AutomationError, ByRef, ByRefElement, ByRefKind, Value};

use super::*;
use crate::backend::occurrences::{BomLevels, Suppressed, SuppressedComponent};

/// One suppressed component of the model.
#[derive(Clone)]
pub(super) struct Hidden {
    name: String,
    id: i64,
    file: String,
}

fn hidden(name: &str, id: i64, file: &str) -> Hidden {
    Hidden { name: name.to_owned(), id, file: file.to_owned() }
}

/// The arguments the reader must send: component type 0 (all), then an empty `long` and an
/// empty array of objects, both by reference.
pub(super) fn check_arguments(args: &[Argument]) {
    let output = |element: ByRefElement, array: bool| {
        Argument::ByRef(ByRef { kind: ByRefKind { element, array }, start: None })
    };
    assert_eq!(
        args,
        [
            Argument::Value(Value::Int(0)),
            output(ByRefElement::I32, false),
            output(ByRefElement::Object, true),
        ]
    );
}

/// The two outputs: the count and one new object per component.
pub(super) fn outputs(fake: &Fake) -> Value {
    let count = fake.suppressed.len();
    let objects = (1..=count).map(|i| fake.mint(format!("sup:{i}"))).collect();
    Value::Array(vec![Value::Int(i64::try_from(count).unwrap()), Value::Array(objects)])
}

/// A member of the component object `id` ("sup:2").
pub(super) fn member(fake: &Fake, id: &str, member: &str) -> Result<Value, AutomationError> {
    let at: usize = id.strip_prefix("sup:").unwrap().parse().unwrap();
    let hidden = &fake.suppressed[at.checked_sub(1).unwrap()];
    match member {
        "Name" => Ok(Value::Str(hidden.name.clone())),
        "OccurrenceID" => Ok(Value::Int(hidden.id)),
        "OccurrenceFileName" => Ok(Value::Str(hidden.file.clone())),
        _ => Err(missing()),
    }
}

fn frame_with(suppressed: Vec<Hidden>) -> Fake {
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.suppressed = suppressed;
    fake
}

fn two() -> Vec<Hidden> {
    vec![hidden("Bolt.par:2", 7, "C:\\Lib\\Bolt.par"), hidden("Lid.par:1", 12, "D:\\Old\\Lid.par")]
}

/// The log lines that touch `object`.
fn calls_to(fake: &Fake, object: &str) -> Vec<String> {
    fake.log().into_iter().filter(|l| l.contains(object)).collect()
}

const THE_CALL: &str = "call_by_ref doc0.GetSuppressedComponents";

#[test]
fn none_suppressed_is_read_as_none_with_one_call_after_the_walk() {
    let fake = frame_with(Vec::new());
    let tree = read(tree_of(&fake, &options(1, &[], 200)).unwrap());
    assert_eq!(tree.suppressed, Suppressed::default());
    assert_eq!(tree.suppressed.count(), Some(0));
    assert_eq!(tree.items.len(), 13);
    let log = fake.log();
    assert_eq!(calls_to(&fake, "GetSuppressedComponents"), [THE_CALL]);
    assert_eq!(log.last().map(String::as_str), Some(THE_CALL));
    assert_eq!(tree.stats.calls, log.len());
    let fake = frame_with(Vec::new());
    let bom = read(bom_of(&fake, &bom_options(BomLevels::Top, 2000)).unwrap());
    assert_eq!(bom.suppressed, Suppressed::default());
    assert_eq!(calls_to(&fake, "GetSuppressedComponents"), [THE_CALL]);
}

#[test]
fn two_suppressed_are_named_and_every_object_is_released() {
    let fake = frame_with(two());
    let tree = read(tree_of(&fake, &options(2, &[], 1000)).unwrap());
    let component = |name: &str, id: i64, file: &str| SuppressedComponent {
        name: Some(name.to_owned()),
        id: Some(id),
        file: Some(file.to_owned()),
    };
    assert_eq!(
        tree.suppressed,
        Suppressed::Read {
            count: 2,
            components: vec![
                component("Bolt.par:2", 7, "C:\\Lib\\Bolt.par"),
                component("Lid.par:1", 12, "D:\\Old\\Lid.par"),
            ],
            capped: false,
        }
    );
    assert_eq!(
        calls_to(&fake, "sup:"),
        [
            "get sup:1.Name",
            "get sup:1.OccurrenceID",
            "get sup:1.OccurrenceFileName",
            "get sup:2.Name",
            "get sup:2.OccurrenceID",
            "get sup:2.OccurrenceFileName",
        ]
    );
    assert_eq!(tree.top_level, 13, "the listing itself is unchanged");
    assert_eq!(tree.stats.calls, fake.log().len());
    // A bill of materials reads only the count, and does not count them as skipped.
    let fake = frame_with(two());
    let bom = read(bom_of(&fake, &bom_options(BomLevels::All, 2000)).unwrap());
    assert_eq!(
        bom.suppressed,
        Suppressed::Read { count: 2, components: Vec::new(), capped: false }
    );
    assert!(calls_to(&fake, "sup:").is_empty());
    assert_eq!(bom.skipped, 2);
}

#[test]
fn a_refused_read_is_unknown_and_the_listing_goes_on() {
    for error in [missing as fn() -> AutomationError, exception] {
        let mut fake = frame_with(two());
        fake.fail_on("doc0", "GetSuppressedComponents", error);
        let tree = read(tree_of(&fake, &options(1, &[], 200)).unwrap());
        assert_eq!(tree.items.len(), 13);
        let Suppressed::Unknown { reason } = &tree.suppressed else {
            panic!("not unknown: {:?}", tree.suppressed)
        };
        assert!(reason.starts_with("Solid Edge refused GetSuppressedComponents: "), "{reason}");
        let mut fake = frame_with(two());
        fake.fail_on("doc0", "GetSuppressedComponents", error);
        let bom = read(bom_of(&fake, &bom_options(BomLevels::All, 2000)).unwrap());
        assert_eq!(bom.suppressed.count(), None);
        assert!(bom.complete && !bom.rows.is_empty());
    }
}

#[test]
fn more_components_than_the_session_holds_is_unknown_and_the_listing_goes_on() {
    let full = || AutomationError::HandleTableFull { limit: 4096 };
    let mut fake = frame_with(two());
    fake.fail_on("doc0", "GetSuppressedComponents", full);
    let tree = read(tree_of(&fake, &options(1, &[], 200)).unwrap());
    assert_eq!(tree.items.len(), 13);
    let Suppressed::Unknown { reason } = &tree.suppressed else {
        panic!("not unknown: {:?}", tree.suppressed)
    };
    assert!(reason.starts_with("too many suppressed components to read at once: "), "{reason}");
}

#[test]
fn a_timeout_or_a_component_gone_still_fails_the_call() {
    let mut fake = frame_with(two());
    fake.fail_on("doc0", "GetSuppressedComponents", timeout);
    assert_eq!(
        tree_of(&fake, &options(1, &[], 200)).unwrap_err(),
        BackendError::Timeout {
            what: "AssemblyDocument.GetSuppressedComponents".to_owned(),
            waited: Duration::from_millis(250)
        }
    );
    let mut fake = frame_with(two());
    fake.fail_on("doc0", "GetSuppressedComponents", timeout);
    let err = bom_of(&fake, &bom_options(BomLevels::Top, 2000)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout);
    // `tree_of` checks that the document and the other component were released too.
    let mut fake = frame_with(two());
    fake.fail_on("sup:2", "OccurrenceID", object_gone);
    assert_eq!(
        tree_of(&fake, &options(1, &[], 200)).unwrap_err(),
        went_away("SuppressComponent.OccurrenceID")
    );
}

#[test]
fn the_cap_limits_the_components_read_and_says_so() {
    let five: Vec<Hidden> =
        (1..=5_i64).map(|i| hidden(&format!("Pin.par:{i}"), i, "C:\\Lib\\Pin.par")).collect();
    let fake = frame_with(five);
    let tree = read(tree_of(&fake, &options(1, &[], 2)).unwrap());
    let Suppressed::Read { count, components, capped } = &tree.suppressed else {
        panic!("not read: {:?}", tree.suppressed)
    };
    assert_eq!((*count, components.len(), *capped), (5, 2, true));
    assert_eq!(components[1].id, Some(2));
    assert_eq!(calls_to(&fake, "sup:").len(), 6, "three gets for each of the first two only");
    // At the cap exactly, nothing is left out.
    let fake = frame_with(two());
    let tree = read(tree_of(&fake, &options(1, &[], 2)).unwrap());
    assert!(matches!(tree.suppressed, Suppressed::Read { count: 2, capped: false, .. }));
}
