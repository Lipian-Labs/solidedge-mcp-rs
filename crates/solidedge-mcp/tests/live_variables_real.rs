// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_variable_set` and a named sketch dimension against the Solid Edge
//! running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_variables_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never touches a document it did not create: it creates one
//! new part document, adds the variable Width (2 in), draws a 1 in disc whose diameter is named
//! TubeOD with the formula Width (so it is drawn at 2 in), extrudes it 1 in, then changes Width
//! to 3 in and compares the volume. Then it asks for a loop (Width = TubeOD), which is refused
//! before anything is sent, and a formula naming something that does not exist, which Solid
//! Edge refuses; after both, Width = 2.5 in still drives the disc. It leaves that one new,
//! unsaved part open; close it without saving. Each COM call times out after 30 s; on any error
//! the test stops at once without retrying. When Solid Edge is not running it says so and
//! passes.
//!
//! The exposure test makes its own part with two variables, exposes one under a name with a
//! comment, checks that the other is refused the same exposed name before anything is sent
//! (so no message box is left), stops exposing, clears the comment, and closes its part
//! without saving.
//!
//! The limit test makes its own part with Width (2 in), puts the range 1 in to 3 in on it,
//! checks that 4 in is refused and 2.5 in taken, that a range without the value is refused,
//! puts the list 1 in, 2.5 in, 3 in and checks that 2 in is refused, removes the limit, then
//! gives Half = Width/2 the range 0.5 in to 1.5 in and checks that Width = 4 in names Half as
//! held back by its limit; it closes its part without saving.

use std::f64::consts::PI;
use std::time::{Duration, Instant};

use solidedge_mcp::backend::formula::FormulaRefusal;
use solidedge_mcp::backend::variable_set::limits::{Limit, LimitGiven};
use solidedge_mcp::backend::variable_set::{
    Change, DimensionName, ExposeBlock, LimitAsk, LimitBlock, LimitPut, LimitState, Marks,
    MarksDone, MarksState, NameKind, SetAction, SetResult, ValueUnits, VariableRefusal,
};
use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, DialogInfo, DocId, Element, ErrorKind,
    ExtrudeSpec, Point, Side, SketchSpec, Units, VariableSetDone, VariableSetSpec,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The disc's drawn diameter and its height, in inches.
const DRAWN_IN: f64 = 1.0;
const HEIGHT_IN: f64 = 1.0;
/// The volume tolerance, cubic inches.
const TOLERANCE_IN3: f64 = 0.001;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The answer of one backend call; any error stops the test at once.
    pub(crate) fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> T {
        let started = Instant::now();
        let result = call();
        let took = started.elapsed();
        match result {
            Ok(value) => {
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                value
            }
            Err(e) => panic!(
                "{label} failed after {} ms ({:?}: {e}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    pub(crate) fn cubic_inches(cubic_metres: f64) -> f64 {
        cubic_metres / Units::Inch.metres().powi(3)
    }

    /// The volume of a disc of `diameter` inches and the test's height, cubic inches.
    pub(crate) fn disc_in3(diameter: f64) -> f64 {
        PI * (diameter / 2.0).powi(2) * HEIGHT_IN
    }

    pub(crate) fn inches(value: f64) -> Change {
        Change::Value { value, units: ValueUnits::Inch }
    }

    /// Set `name` in `doc` and print what came back.
    pub(crate) fn set(
        backend: &ComBackend,
        doc: DocId,
        name: &str,
        change: Change,
    ) -> VariableSetDone {
        let spec = VariableSetSpec::new(doc, name, change).unwrap();
        let done = timed(&format!("set {name}"), || backend.variable_set(&spec));
        println!("  {:?}, scan {:?}, outcome {:?}", done.action, done.scan, done.outcome);
        done
    }

    /// The change went through without a failed feature.
    pub(crate) fn changed(label: &str, done: VariableSetDone) -> SetResult {
        let result = done.outcome.unwrap_or_else(|r| panic!("{label}: refused {r:?}"));
        assert!(result.failed.is_empty(), "{label}: failed {:?}", result.failed);
        result
    }

    /// Ask for only the exposure and comment of `name` in `doc`.
    pub(crate) fn mark_outcome(
        backend: &ComBackend,
        doc: DocId,
        (name, marks): (&str, Marks),
    ) -> Result<SetResult, VariableRefusal> {
        let spec = VariableSetSpec::new(doc, name, Change::Keep).unwrap().with_marks(marks);
        let done = timed(&format!("mark {name}"), || backend.variable_set(&spec));
        println!("  outcome {:?}", done.outcome);
        done.outcome
    }

    /// Set only the exposure and comment of `name` in `doc`, and how that went.
    pub(crate) fn mark(
        backend: &ComBackend,
        doc: DocId,
        (name, marks): (&str, Marks),
    ) -> MarksDone {
        let outcome = mark_outcome(backend, doc, (name, marks));
        let result = outcome.unwrap_or_else(|r| panic!("mark {name}: refused {r:?}"));
        result.marks.unwrap_or_else(|| panic!("mark {name}: nothing reported"))
    }

    /// What was read back after a put that Solid Edge did not refuse.
    pub(crate) fn read_back(label: &str, done: MarksDone) -> MarksState {
        match done {
            MarksDone::Put { after, refused, .. } if refused.is_empty() => after,
            other => panic!("{label}: {other:?}"),
        }
    }

    /// A limit in inches.
    pub(crate) fn limit_in(given: &LimitGiven) -> LimitAsk {
        LimitAsk::new(given, Some(ValueUnits::Inch)).unwrap().expect("a limit")
    }

    /// The range `min` to `max` inches, both ends allowed.
    pub(crate) fn range_in(min: f64, max: f64) -> LimitAsk {
        limit_in(&LimitGiven { min: Some(min), max: Some(max), ..LimitGiven::default() })
    }

    /// Set `change` and `limit` on `name` in `doc`, the numbers in inches.
    pub(crate) fn set_limit(
        backend: &ComBackend,
        doc: DocId,
        (name, change, limit): (&str, Change, Option<LimitAsk>),
    ) -> VariableSetDone {
        let spec = VariableSetSpec::new(doc, name, change).unwrap();
        let spec = spec.with_limit(limit).unwrap().with_units(Some(ValueUnits::Inch));
        let done = timed(&format!("limit {name}"), || backend.variable_set(&spec));
        println!("  outcome {:?}", done.outcome);
        done
    }

    /// The limit read back after a limit was sent without a refusal.
    pub(crate) fn limit_read(label: &str, done: VariableSetDone) -> LimitState {
        let limit = changed(label, done).limit.unwrap_or_else(|| panic!("{label}: no limit"));
        assert_eq!(limit.put, Some(LimitPut::Sent { refused: None }), "{label}");
        limit.after
    }

    /// Whether `state` is the limit `asked` put.
    pub(crate) fn holds_asked(state: &LimitState, asked: &LimitAsk) -> bool {
        match (state, asked) {
            (LimitState::Limited(held), LimitAsk::Put { limit, .. }) => held.same(limit),
            (LimitState::NoLimit, LimitAsk::Clear) => true,
            _ => false,
        }
    }

    pub(crate) fn assert_volume(label: &str, cubic_metres: Option<f64>, expected_in3: f64) {
        let volume = cubic_inches(cubic_metres.expect("a body volume"));
        println!("  {label}: {volume:.6} in^3 (expected {expected_in3:.6})");
        assert!((volume - expected_in3).abs() <= TOLERANCE_IN3, "{label}: {volume} in^3");
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn a_named_diameter_follows_its_variable_and_a_loop_is_refused() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let doc = part.id;
    println!("part_new: {doc}");

    let added = set(&backend, doc, "Width", inches(2.0));
    assert_eq!(added.action, SetAction::Added);
    let width = changed("add Width", added).entry.expect("Width read back");
    let width_m = width.value.expect("Width's value");
    assert!((width_m - 2.0 * Units::Inch.metres()).abs() < 1e-9, "Width is {width_m} m");

    let m = Units::Inch.metres();
    let disc = Element::Circle { centre: Point { x: 0.0, y: 0.0 }, radius: DRAWN_IN / 2.0 * m };
    let name = DimensionName {
        element: 0,
        kind: NameKind::Diameter,
        name: "TubeOD".to_owned(),
        formula: Some("Width".to_owned()),
    };
    let spec = SketchSpec::new(doc, 1, vec![disc], None).unwrap().with_names(vec![name]).unwrap();
    let done = timed("sketch (disc)", || backend.sketch(&spec));
    let names = &done.constraints.names;
    println!("  names {names:?}");
    let named = names[0].outcome.as_ref().unwrap_or_else(|why| panic!("not named: {why}"));
    assert!(named.formula_refused.is_none(), "{named:?}");
    assert!(named.resized(), "the formula should give 2 in, not the 1 in drawn: {named:?}");
    let diameter = named.value.expect("TubeOD's value");
    assert!((diameter - width_m).abs() < 1e-9, "TubeOD is {diameter} m");
    let sketch = done.id.unwrap_or_else(|| panic!("Profile.End answered {}", done.status));

    let extent = (HEIGHT_IN * m).into();
    let extrude = ExtrudeSpec { document: doc, sketch, extent, side: Side::Right };
    let feature = timed("extrude", || backend.extrude(&extrude));
    assert_volume("volume at Width 2 in", feature.volume, disc_in3(2.0));

    let edited = set(&backend, doc, "Width", inches(3.0));
    assert_eq!(edited.action, SetAction::Edited);
    let result = changed("Width to 3 in", edited);
    let tube = result.dependents.iter().find(|d| d.name == "TubeOD").expect("TubeOD follows");
    let tube_m = tube.value.expect("TubeOD's value");
    assert!((tube_m - 3.0 * m).abs() < 1e-9, "TubeOD is {tube_m} m");
    assert_volume("volume before", result.volume_before, disc_in3(2.0));
    assert_volume("volume after", result.volume_after, disc_in3(3.0));

    let looped = set(&backend, doc, "Width", Change::Formula("TubeOD".to_owned()));
    let path = ["Width", "TubeOD", "Width"].map(str::to_owned).to_vec();
    assert_eq!(looped.outcome, Err(VariableRefusal::Loop(path)));

    let unknown = set(&backend, doc, "Width", Change::Formula("NoSuchName * 2".to_owned()));
    assert_eq!(unknown.outcome, Err(VariableRefusal::SolidEdge(FormulaRefusal::UnknownName)));

    let again = changed("Width to 2.5 in", set(&backend, doc, "Width", inches(2.5)));
    assert_volume("volume after the refusals", again.volume_after, disc_in3(2.5));
    // Kept by the registry: the document and the disc's profile.
    assert_eq!(backend.live_handles().unwrap(), Some(2));
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn angles_and_counts_are_not_taken_for_distances() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let value = |value, units| Change::Value { value, units };
    let half = |of: &str| Change::Formula(format!("{of}/2"));
    let (deg, none) = (ValueUnits::Degree, ValueUnits::Scalar);
    for (name, change, units, expected) in [
        ("Bend", value(30.0, deg), None, 30_f64.to_radians()),
        ("Bend", value(45.0, deg), None, 45_f64.to_radians()),
        ("BendHalf", half("Bend"), Some(deg), 22.5_f64.to_radians()),
        ("Count", value(4.0, none), None, 4.0),
        ("Count", value(6.0, none), None, 6.0),
        ("CountHalf", half("Count"), Some(none), 3.0),
    ] {
        let spec = VariableSetSpec::new(part.id, name, change).unwrap().with_units(units);
        let done = timed(&format!("set {name}"), || backend.variable_set(&spec));
        let read = changed(name, done).entry.and_then(|e| e.value).expect("the value read back");
        println!("  {name} = {read} (expected {expected})");
        assert!((read - expected).abs() < 1e-9, "{name} is {read}");
    }
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and closes it without saving"]
fn a_variable_is_exposed_and_commented_and_a_name_in_use_is_refused() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let doc = part.id;
    for name in ["Width", "Height"] {
        changed(name, set(&backend, doc, name, inches(2.0)));
    }
    let state = |exposed: bool, name: &str, comment: &str| MarksState {
        exposed: Some(exposed),
        expose_name: Some(name.to_owned()),
        comment: Some(comment.to_owned()),
    };

    let asked = Marks::new(None, Some("Tube OD"), Some("Outer size")).unwrap();
    let exposed = read_back("expose Width", mark(&backend, doc, ("Width", asked)));
    assert_eq!(exposed, state(true, "Tube OD", "Outer size"));

    // The same exposed name for Height is refused by the tool, so Solid Edge never sees it.
    let same = Marks::new(None, Some(" tube od "), None).unwrap();
    let refused = mark_outcome(&backend, doc, ("Height", same));
    let taken = ExposeBlock::Taken { name: "tube od".to_owned(), by: "Width".to_owned() };
    assert_eq!(refused, Err(VariableRefusal::Exposure(taken)));
    let dialog = backend.dialog();
    assert!(matches!(dialog, DialogInfo::None), "a dialog is open: {dialog:?}");

    let undo = Marks::new(Some(false), None, Some("")).unwrap();
    let hidden = read_back("un-expose Width", mark(&backend, doc, ("Width", undo)));
    assert_eq!(hidden, state(false, "Tube OD", ""));

    let discard = CloseSpec { document: doc, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = closed.unwrap_or_else(|refusal| panic!("close was refused: {refusal}"));
    assert!(closed.count_dropped(), "{closed:?}");
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and closes it without saving"]
fn a_range_refuses_a_value_outside_a_list_is_put_and_a_held_back_entry_is_named() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let doc = part.id;
    let m = Units::Inch.metres();
    changed("Width", set(&backend, doc, "Width", inches(2.0)));

    let range = range_in(1.0, 3.0);
    let put = set_limit(&backend, doc, ("Width", Change::Keep, Some(range.clone())));
    let read = limit_read("range", put);
    assert!(holds_asked(&read, &range), "{read:?}");
    let outside = set(&backend, doc, "Width", inches(4.0));
    assert!(matches!(outside.outcome, Err(VariableRefusal::Limit(LimitBlock::Outside { .. }))));
    let inside = changed("Width to 2.5 in", set(&backend, doc, "Width", inches(2.5)));
    let width = inside.entry.and_then(|e| e.value).expect("Width's value");
    assert!((width - 2.5 * m).abs() < 1e-9, "Width is {width} m");

    let without = set_limit(&backend, doc, ("Width", Change::Keep, Some(range_in(3.0, 4.0))));
    let refused = match without.outcome {
        Err(VariableRefusal::Limit(LimitBlock::WouldNotHold { value })) => value,
        other => panic!("a range without the value: {other:?}"),
    };
    assert!((refused - 2.5 * m).abs() < 1e-9, "the value refused is {refused} m");

    let allowed = Some(vec![1.0, 2.5, 3.0]);
    let list = limit_in(&LimitGiven { allowed, ..LimitGiven::default() });
    let put = set_limit(&backend, doc, ("Width", Change::Keep, Some(list.clone())));
    let read = limit_read("list", put);
    assert!(holds_asked(&read, &list), "{read:?}");
    let off_list = set(&backend, doc, "Width", inches(2.0));
    assert!(matches!(off_list.outcome, Err(VariableRefusal::Limit(LimitBlock::Outside { .. }))));

    let clear = set_limit(&backend, doc, ("Width", Change::Keep, Some(LimitAsk::Clear)));
    assert_eq!(limit_read("clear", clear), LimitState::NoLimit);

    let half = Change::Formula("Width/2".to_owned());
    changed("Half", set_limit(&backend, doc, ("Half", half, None)));
    let put = set_limit(&backend, doc, ("Half", Change::Keep, Some(range_in(0.5, 1.5))));
    let read = limit_read("half", put);
    assert!(matches!(read, LimitState::Limited(Limit::Range(_))), "{read:?}");
    let wider = set(&backend, doc, "Width", inches(4.0));
    let held = wider.outcome.expect("Width to 4 in").held;
    println!("  held {held:?}");
    let half = held.iter().find(|h| h.name == "Half").expect("Half is held back");
    assert!((half.value - 1.25 * m).abs() < 1e-9 && (half.refused - 2.0 * m).abs() < 1e-9);

    let discard = CloseSpec { document: doc, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = closed.unwrap_or_else(|refusal| panic!("close was refused: {refusal}"));
    assert!(closed.count_dropped(), "{closed:?}");
}
