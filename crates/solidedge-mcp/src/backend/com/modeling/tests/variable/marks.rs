// SPDX-License-Identifier: MIT OR Apache-2.0
//! The exposure and comment of `se_variable_set` against the scripted object model: the reads
//! before, the other entries' exposed names, the refusal of a name in use or of entries that
//! do not answer before anything is sent (also with a value in the same call), each put and
//! the read-back, and that no handle is left. Names and texts are invented.

use se_com::automation::Value;

use super::super::fake::{Fake, disconnected};
use super::{inches, position, registered, sent, step, table};
use crate::backend::com::modeling::variable_set;
use crate::backend::modeling::{DocId, Registered};
use crate::backend::variable_set::{
    Change, ExposeBlock, Marks, MarksDone, MarksState, SetResult, VariableRefusal, VariableSetDone,
    VariableSetSpec,
};
use crate::backend::{BackendError, ErrorKind};

/// The comment the scripted `SetComment` stores.
const COMMENT: &str = "Outer size";

fn text(value: &str) -> Value {
    Value::Str(value.to_owned())
}

/// Script `entry` as not exposed, without an exposed name or a comment; putting `ExposeName`
/// exposes it and `SetComment` stores [`COMMENT`].
fn plain(f: &mut Fake, entry: &str) {
    f.val(entry, "Expose", Value::Int(0));
    f.val(entry, "ExposeName", text(""));
    f.val(entry, "GetComment", text(""));
    f.val(entry, "SetComment", Value::Empty);
    f.effect((entry, "ExposeName"), (entry, "Expose"), Value::Int(1));
    f.effect((entry, "SetComment"), (entry, "GetComment"), text(COMMENT));
}

/// The variable table with Width as [`plain`] and the dimension TubeOD exposed as `held`.
fn exposable(held: &str) -> Fake {
    let mut f = table();
    plain(&mut f, "width");
    f.val("e1", "Expose", Value::Int(0));
    f.val("e2", "Expose", Value::Int(1));
    f.val("e2", "ExposeName", text(held));
    f
}

fn named(name: &str) -> Marks {
    Marks::new(None, Some(name), None).unwrap()
}

fn exposing(expose: bool) -> Marks {
    Marks::new(Some(expose), None, None).unwrap()
}

fn run(fake: &Fake, name: &str, marks: Marks) -> Result<VariableSetDone, BackendError> {
    let mut registry = registered(fake);
    let spec = VariableSetSpec::new(DocId(1), name, Change::Keep).unwrap().with_marks(marks);
    step(fake, &mut registry, |r, g| variable_set(r, g, &spec))
}

fn result(fake: &Fake, marks: Marks) -> SetResult {
    run(fake, "Width", marks).unwrap().outcome.unwrap()
}

/// Why the exposure of `name` was refused, with `change` in the same call.
fn block(fake: &Fake, (name, change): (&str, Change), marks: Marks) -> ExposeBlock {
    let mut registry = registered(fake);
    let spec = VariableSetSpec::new(DocId(1), name, change).unwrap().with_marks(marks);
    let done = step(fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap();
    match done.outcome {
        Err(VariableRefusal::Exposure(block)) => block,
        other => panic!("{other:?}"),
    }
}

fn taken(name: &str) -> ExposeBlock {
    ExposeBlock::Taken { name: name.to_owned(), by: "TubeOD".to_owned() }
}

fn state(exposed: bool, name: &str, comment: &str) -> MarksState {
    MarksState {
        exposed: Some(exposed),
        expose_name: Some(name.to_owned()),
        comment: Some(comment.to_owned()),
    }
}

/// Whether anything was put on an entry.
fn put(fake: &Fake) -> bool {
    fake.log().iter().any(|l| l.starts_with("put ") || l.contains(".SetComment"))
}

#[test]
fn an_exposed_name_is_put_after_the_others_are_read_and_is_read_back() {
    let fake = exposable("Tube OD");
    let result = result(&fake, named(" Width OD "));
    let expected = MarksDone::Put {
        before: state(false, "", ""),
        after: state(true, "Width OD", ""),
        refused: Vec::new(),
    };
    assert_eq!(result.marks, Some(expected));
    assert_eq!(result.entry.unwrap().name, "Width");
    let log = fake.log();
    let read = position(&log, "get e2.ExposeName");
    assert!(read < position(&log, "put width.ExposeName=Width OD"), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("put width.Expose=")), "{log:?}");
    assert!(!sent(&fake), "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_name_another_exposed_entry_has_is_refused_and_nothing_is_put() {
    let cases = [
        (Marks::new(None, Some(" tube od"), Some(COMMENT)).unwrap(), "Tube OD", "tube od"),
        // Exposing without a name would give the entry its own name.
        (exposing(true), "WIDTH", "Width"),
    ];
    for (marks, held, wanted) in cases {
        let fake = exposable(held);
        let block = block(&fake, ("Width", Change::Keep), marks);
        assert_eq!(block, taken(wanted), "{held}");
        assert!(!put(&fake), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"], "{held}");
    }
}

#[test]
fn a_name_in_use_is_refused_before_a_value_is_sent() {
    let cases = [
        // An existing variable, a new one, and a new one that would be exposed as itself.
        ("Width", named("tube od"), "Tube OD", "tube od"),
        ("Height", named("Tube OD"), "Tube OD", "Tube OD"),
        ("Height", exposing(true), "HEIGHT", "Height"),
    ];
    for (name, marks, held, wanted) in cases {
        let fake = exposable(held);
        let block = block(&fake, (name, inches(3.0)), marks);
        assert_eq!(block, taken(wanted), "{name} {held}");
        assert!(!sent(&fake) && !put(&fake), "{:?}", fake.log());
        assert!(!fake.log().contains(&"call view.Fit".to_owned()), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"], "{name} {held}");
    }
}

#[test]
fn another_entry_that_does_not_answer_stops_the_exposure() {
    let mut no_expose = exposable("Tube OD");
    no_expose.unset("e2", "Expose");
    let mut no_name = exposable("Tube OD");
    no_name.unset("e2", "ExposeName");
    for (fake, what) in [(no_expose, "Expose"), (no_name, "ExposeName")] {
        // Width itself is passed over; TubeOD is not counted as read.
        let block = block(&fake, ("Width", inches(3.0)), named("Width OD"));
        assert_eq!(block, ExposeBlock::Unchecked { read: 1, total: Some(2) }, "{what}");
        assert!(!sent(&fake) && !put(&fake), "{what}: {:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"], "{what}");
    }
}

#[test]
fn expose_alone_needs_the_present_exposed_name_to_be_read() {
    let mut fake = exposable("Tube OD");
    fake.unset("width", "ExposeName");
    let block = block(&fake, ("Width", Change::Keep), exposing(true));
    assert_eq!(block, ExposeBlock::OwnNameUnread);
    assert!(!put(&fake), "{:?}", fake.log());
    // The other entries were not read either: the name to look for is not known.
    let scans = fake.log().iter().filter(|l| l.starts_with("call vars.Query")).count();
    assert_eq!(scans, 1, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn expose_alone_looks_for_the_exposed_name_the_entry_holds() {
    let mut fake = exposable("old name");
    fake.val("width", "ExposeName", text("Old Name"));
    let block = block(&fake, ("Width", Change::Keep), exposing(true));
    assert_eq!(block, taken("Old Name"));
    assert!(!put(&fake), "{:?}", fake.log());
}

#[test]
fn an_exposed_name_of_an_entry_that_is_not_exposed_is_free() {
    let mut fake = exposable("Width OD");
    fake.val("e2", "Expose", Value::Int(0));
    let result = result(&fake, named("Width OD"));
    assert!(matches!(result.marks, Some(MarksDone::Put { .. })), "{:?}", result.marks);
    assert!(!fake.log().contains(&"get e2.ExposeName".to_owned()), "{:?}", fake.log());
}

#[test]
fn expose_alone_puts_one_or_zero() {
    for (expose, line) in [(true, "put width.Expose=1"), (false, "put width.Expose=0")] {
        let fake = exposable("Tube OD");
        let result = result(&fake, exposing(expose));
        let Some(MarksDone::Put { after, refused, .. }) = result.marks else {
            panic!("{:?}", result.marks)
        };
        assert_eq!((after.exposed, refused.len()), (Some(expose), 0));
        let log = fake.log();
        position(&log, line);
        assert!(!log.iter().any(|l| l.starts_with("put width.ExposeName")), "{log:?}");
        // The other entries are read only when the entry gets exposed.
        let scans = log.iter().filter(|l| l.starts_with("call vars.Query")).count();
        assert_eq!(scans, if expose { 2 } else { 1 }, "{log:?}");
    }
}

#[test]
fn a_comment_is_set_or_cleared_and_read_back() {
    for comment in [COMMENT, ""] {
        let mut fake = exposable("Tube OD");
        fake.no_effects_on("width");
        fake.val("width", "GetComment", text("Old"));
        fake.effect(("width", "SetComment"), ("width", "GetComment"), text(comment));
        let result = result(&fake, Marks::new(None, None, Some(comment)).unwrap());
        let Some(MarksDone::Put { before, after, .. }) = result.marks else {
            panic!("{:?}", result.marks)
        };
        assert_eq!(before.comment.as_deref(), Some("Old"));
        assert_eq!(after.comment.as_deref(), Some(comment));
        let log = fake.log();
        position(&log, &format!("call width.SetComment({comment})"));
        assert!(!log.iter().any(|l| l.starts_with("put ")), "{log:?}");
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn the_marks_follow_a_value_step() {
    let fake = exposable("Tube OD");
    let mut registry = registered(&fake);
    let marks = Marks::new(None, Some("Width OD"), Some(COMMENT)).unwrap();
    let spec = VariableSetSpec::new(DocId(1), "Width", inches(3.0)).unwrap().with_marks(marks);
    let done = step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap();
    let result = done.outcome.unwrap();
    let expected = MarksDone::Put {
        before: state(false, "", ""),
        after: state(true, "Width OD", COMMENT),
        refused: Vec::new(),
    };
    assert_eq!(result.marks, Some(expected));
    assert_eq!(result.volume_after, Some(5.0e-6));
    let log = fake.log();
    // The other entries are read before the edit, the puts follow it.
    assert!(position(&log, "get e2.ExposeName") < position(&log, "call vars.Edit(Width,3 in)"));
    let edited = position(&log, "call vars.Edit(Width,3 in)");
    let named = position(&log, "put width.ExposeName=Width OD");
    let commented = position(&log, "call width.SetComment(Outer size)");
    assert!(edited < named && named < commented, "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_new_variable_gets_its_marks_after_it_is_added() {
    let mut fake = exposable("Tube OD");
    fake.obj("vars", "Translate(Height)", "height");
    fake.val("height", "Value", Value::Float(0.05));
    plain(&mut fake, "height");
    let mut registry = registered(&fake);
    let spec = VariableSetSpec::new(DocId(1), "Height", inches(2.0)).unwrap();
    let spec = spec.with_marks(named("Overall height"));
    let done = step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap();
    let log = fake.log();
    let added = position(&log, "call vars.Add(Height,2 in,1)");
    assert!(added < position(&log, "put height.ExposeName=Overall height"), "{log:?}");
    let marks = done.outcome.unwrap().marks;
    assert!(matches!(marks, Some(MarksDone::Put { .. })), "{marks:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn marks_alone_need_an_existing_name() {
    let fake = exposable("Tube OD");
    let done = run(&fake, "Height", named("Overall height")).unwrap();
    assert_eq!(done.outcome, Err(VariableRefusal::NotThere));
    assert!(!put(&fake) && !sent(&fake), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_refused_put_and_a_differing_read_back_are_reported_as_read() {
    let mut fake = exposable("Tube OD");
    fake.no_effects_on("width");
    fake.refuse_put("width", "ExposeName");
    let marks = Marks::new(None, Some("Width OD"), Some(COMMENT)).unwrap();
    let result = result(&fake, marks);
    let Some(MarksDone::Put { after, refused, .. }) = result.marks else {
        panic!("{:?}", result.marks)
    };
    // Nothing took: the read-back is what Solid Edge holds, not what was asked.
    assert_eq!(after, state(false, "", ""));
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].contains("Variable.ExposeName (put) failed"), "{refused:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn entries_that_cannot_all_be_read_stop_an_exposed_name() {
    let mut no_query = exposable("Tube OD");
    no_query.unset("vars", "Query");
    no_query.val("vars", "Count", Value::Int(1));
    no_query.obj("vars", "Item(1)", "e1");
    let mut short = exposable("Tube OD");
    short.val("list", "Count", Value::Int(3));
    let cases = [
        (no_query, ExposeBlock::Unchecked { read: 0, total: None }),
        (short, ExposeBlock::Unchecked { read: 2, total: Some(3) }),
    ];
    for (fake, expected) in cases {
        let block = block(&fake, ("Width", Change::Keep), named("Width OD"));
        assert_eq!(block, expected);
        assert!(!put(&fake), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_disconnect_during_a_put_leaves_no_live_handle() {
    let mut fake = exposable("Tube OD");
    fake.fail_put("width", "ExposeName", disconnected);
    let mut registry = registered(&fake);
    let spec = VariableSetSpec::new(DocId(1), "Width", Change::Keep).unwrap();
    let spec = spec.with_marks(named("Width OD"));
    let err = step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}
