// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_sweep` against the scripted double: the path drawn as an open profile with its joints
//! tied, the 15 arguments of the add call, a new body against an existing one, a failed sweep
//! deleted again, what an error says about the model, and the handles released on every path.

use se_com::automation::Value;

use super::fake::{Fake, refused, timeout};
use super::{DOC, SKETCH, STATUS_OK, changed, model, position, sketched, step};
use crate::backend::com::modeling::{Registry, sweep};
use crate::backend::modeling::sweep::{PathInput, SectionSketch, SweepDone, SweepSpec};
use crate::backend::modeling::{
    DocId, Element, FEATURE_ADDED, FEATURE_MAY_BE_ADDED, Point, SketchId, Units,
};
use crate::backend::{BackendError, ErrorKind};

/// The `Status` number of a failed feature.
const STATUS_FAILED: i64 = 1_216_476_311;
/// The body's volume before and after a scripted sweep onto it (cubic metres).
const BEFORE: f64 = 2.5e-6;
const AFTER: f64 = 3.1e-6;
/// The 15 arguments: one path, one section, both profiles, zero origin and segment map,
/// material to the left, no start or end extent.
const ARGS: &str = "(1,objects[path],Array([Int(48)]),1,objects[profile],Array([Int(48)]),\
                    Array([Int(0)]),Array([Int(0)]),1,44,0,Nothing,44,0,Nothing)";

/// What the fake looks like before the sweep.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    /// A part without a body: the sweep is its first feature.
    NewPart,
    /// A part with a body of [`BEFORE`].
    Body,
}

fn p(x: f64, y: f64) -> Point {
    Point { x, y }
}

/// Line 30 mm, arc R20 a quarter turn, arc R20 a quarter turn back, line 30 mm, in metres.
fn s_bend() -> Vec<Element> {
    vec![
        Element::Line { start: p(0.0, 0.0), end: p(0.03, 0.0) },
        Element::Arc { centre: p(0.03, 0.02), start: p(0.03, 0.0), end: p(0.05, 0.02) },
        Element::Arc { centre: p(0.07, 0.02), start: p(0.07, 0.04), end: p(0.05, 0.02) },
        Element::Line { start: p(0.07, 0.04), end: p(0.1, 0.04) },
    ]
}

/// The ring (sketch-1, on plane 3) swept along `elements` on plane 2.
fn spec_along(elements: Vec<Element>) -> SweepSpec {
    let section = SectionSketch { id: SKETCH, plane: 3, loops: 1 };
    let path = PathInput { plane: 2, elements, units: Units::Millimetre };
    SweepSpec::new(DOC, section, path).unwrap()
}

/// The model, scripted for a sweep: the next profile is `path` with its own collections, and
/// the add call answers a feature `swept` that is OK and is entry 4 of the feature list.
fn scripted(start: Start) -> Fake {
    let mut f = model();
    f.val("plane2", "Name", Value::Str("Front".to_owned()));
    f.obj("path", "Lines2d", "plines");
    f.obj("plines", "AddBy2Points", "pline");
    f.obj("path", "Arcs2d", "parcs");
    f.obj("parcs", "AddByCenterStartEnd", "parc");
    f.obj("path", "Relations2d", "prels");
    f.obj("prels", "AddKeypoint", "prel");
    f.obj("prels", "AddTangent", "prel");
    f.val("path", "End", Value::Int(0));
    f.val("set", "Delete", Value::Empty);
    f.obj("feats", "Item(4)", "swept");
    f.val("swept", "Name", Value::Str("Sweep 1".to_owned()));
    f.val("swept", "Status", Value::Int(STATUS_OK));
    f.val("swept", "Delete", Value::Empty);
    let add = match start {
        Start::NewPart => {
            f.obj("models", "AddSweptProtrusion", "model");
            f.effect(("models", "AddSweptProtrusion"), ("models", "Count"), Value::Int(1));
            ("models", "AddSweptProtrusion")
        }
        Start::Body => {
            f.val("models", "Count", Value::Int(1));
            f.obj("model", "SweptProtrusions", "sweeps");
            f.obj("sweeps", "Add", "swept");
            ("sweeps", "Add")
        }
    };
    f.effect(add, ("feats", "Count"), Value::Int(4));
    f.effect(add, ("body", "Volume"), Value::Float(AFTER));
    f
}

/// `fake` with the ring ended as sketch-1; profiles added from now on are `path`.
fn ready(mut fake: Fake) -> (Fake, Registry) {
    let registry = sketched(&fake, false);
    fake.obj("profiles", "Add", "path");
    (fake, registry)
}

/// Sweep the ring along `elements` in a scripted part.
fn sweep_along(fake: Fake, elements: Vec<Element>) -> (Result<SweepDone, BackendError>, Fake) {
    let (fake, mut registry) = ready(fake);
    let spec = spec_along(elements);
    let result = step(&fake, &mut registry, |r, g| sweep(r, g, &spec));
    (result, fake)
}

/// Sweep the ring along the S-bend.
fn bend(fake: Fake) -> (Result<SweepDone, BackendError>, Fake) {
    sweep_along(fake, s_bend())
}

/// How many log lines start with `prefix`.
fn count(fake: &Fake, prefix: &str) -> usize {
    fake.log().iter().filter(|l| l.starts_with(prefix)).count()
}

/// The cause of a failed call.
fn cause(result: Result<SweepDone, BackendError>) -> String {
    match result {
        Err(BackendError::Failed { cause }) => cause,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_path_is_drawn_on_its_plane_and_ended_as_an_open_profile() {
    let (done, fake) = bend(scripted(Start::NewPart));
    assert_eq!(done.unwrap().plane_name.as_deref(), Some("Front"));
    let log = fake.log();
    let plane = position(&log, "call planes.Item(2)");
    let profile = position(&log, "call profiles.Add(plane2)");
    let first = position(&log, "call plines.AddBy2Points(0,0,0.03,0)");
    let arc = position(&log, "call parcs.AddByCenterStartEnd(0.03,0.02,0.03,0,0.05,0.02)");
    let ended = position(&log, "call path.End(0)");
    assert!(plane < profile && profile < first && first < arc && arc < ended, "{log:?}");
    assert_eq!(count(&fake, "call plines.AddBy2Points("), 2, "{log:?}");
    assert_eq!(count(&fake, "call parcs.AddByCenterStartEnd("), 2, "{log:?}");
}

#[test]
fn every_joint_is_tied_and_tangent_neighbours_get_a_tangent_relation() {
    let (done, fake) = bend(scripted(Start::NewPart));
    assert!(done.unwrap().tangents_refused.is_empty());
    let log = fake.log();
    for line in [
        "call prels.AddKeypoint(pline,1,parc,1)",
        "call prels.AddKeypoint(parc,2,parc,2)",
        "call prels.AddKeypoint(parc,1,pline,0)",
        "call prels.AddTangent(parc,parc)",
    ] {
        position(&log, line);
    }
    // A line goes first, also where the arc is the joint's first element.
    assert_eq!(count(&fake, "call prels.AddTangent(pline,parc)"), 2, "{log:?}");
    assert_eq!(count(&fake, "call prels.AddKeypoint("), 3, "{log:?}");
    let tied = position(&log, "call prels.AddKeypoint(parc,1,pline,0)");
    assert!(tied < position(&log, "call path.End(0)"), "{log:?}");
}

#[test]
fn a_corner_is_tied_without_a_tangent_relation() {
    let corner = vec![
        Element::Line { start: p(0.0, 0.0), end: p(0.03, 0.0) },
        Element::Line { start: p(0.03, 0.0), end: p(0.03, 0.04) },
    ];
    let (done, fake) = sweep_along(scripted(Start::NewPart), corner);
    done.unwrap();
    position(&fake.log(), "call prels.AddKeypoint(pline,1,pline,0)");
    assert_eq!(count(&fake, "call prels.AddTangent("), 0, "{:?}", fake.log());
}

#[test]
fn a_single_element_needs_no_relations() {
    let straight = vec![Element::Line { start: p(0.0, 0.0), end: p(0.05, 0.0) }];
    let (done, fake) = sweep_along(scripted(Start::NewPart), straight);
    done.unwrap();
    assert_eq!(count(&fake, "get path.Relations2d"), 0, "{:?}", fake.log());
}

#[test]
fn the_first_feature_sends_the_fifteen_arguments_to_models() {
    let (done, fake) = bend(scripted(Start::NewPart));
    let done = done.unwrap();
    assert_eq!(done.feature.method, "Models.AddSweptProtrusion");
    assert_eq!((done.had_body, done.volume_before), (false, None));
    let log = fake.log();
    let ended = position(&log, "call path.End(0)");
    let sent = position(&log, &format!("call models.AddSweptProtrusion{ARGS}"));
    assert!(ended < sent, "{log:?}");
    assert_eq!(count(&fake, "call sweeps.Add"), 0, "{log:?}");
}

#[test]
fn a_part_with_a_body_gets_the_sweep_through_its_first_model() {
    let (done, fake) = bend(scripted(Start::Body));
    let done = done.unwrap();
    assert_eq!(done.feature.method, "SweptProtrusions.Add");
    assert_eq!((done.had_body, done.volume_before), (true, Some(BEFORE)));
    assert_eq!(done.feature.volume, Some(AFTER));
    assert!((done.gain().unwrap() - (AFTER - BEFORE)).abs() < 1e-18);
    let log = fake.log();
    let read = position(&log, "get body.Volume");
    let collection = position(&log, "get model.SweptProtrusions");
    let sent = position(&log, &format!("call sweeps.Add{ARGS}"));
    assert!(read < collection && collection < sent, "{log:?}");
    assert_eq!(count(&fake, "call models.AddSweptProtrusion"), 0, "{log:?}");
}

#[test]
fn both_profiles_are_hidden_and_the_feature_is_read_back() {
    for start in [Start::NewPart, Start::Body] {
        let (done, fake) = bend(scripted(start));
        let done = done.unwrap();
        let log = fake.log();
        let path = position(&log, "put path.Visible=false");
        let section = position(&log, "put profile.Visible=false");
        let fitted = position(&log, "call view.Fit");
        assert!(path < section && section < fitted, "{log:?}");
        let entry = done.feature.feature.unwrap();
        assert_eq!(entry.name.unwrap().text, "Sweep 1");
        assert_eq!((done.feature.before, done.feature.after), (Some(3), Some(4)));
        assert_eq!(done.feature.shells, Some(1));
        // Kept by the registry: the document and the section's profile.
        assert_eq!(fake.live_names(), ["doc", "profile"]);
    }
}

#[test]
fn a_failed_sweep_is_deleted_again_with_the_paths_profile() {
    for start in [Start::NewPart, Start::Body] {
        let mut fake = scripted(start);
        fake.val("swept", "Status", Value::Int(STATUS_FAILED));
        let (done, fake) = bend(fake);
        let cause = cause(done);
        assert!(cause.contains("the sweep of sketch-1 along the path made no body"), "{cause}");
        assert!(cause.contains("were deleted again"), "{cause}");
        assert!(cause.contains("not square to the path"), "{cause}");
        assert!(cause.contains("a bend tighter than the section allows"), "{cause}");
        let log = fake.log();
        let feature = position(&log, "call swept.Delete");
        let set = position(&log, "call set.Delete");
        assert!(feature < set, "{log:?}");
        assert_eq!(count(&fake, "put "), 0, "{log:?}");
        assert_eq!(fake.live_names(), ["doc", "profile"]);
    }
}

#[test]
fn a_new_part_that_still_has_no_model_counts_as_a_failed_sweep() {
    let mut fake = scripted(Start::NewPart);
    fake.no_effects_on("models");
    let (done, fake) = bend(fake);
    let cause = cause(done);
    assert!(cause.contains("made no body"), "{cause}");
    assert!(cause.contains("were deleted again"), "{cause}");
    // No new entry appeared, so only the path's profile set is deleted.
    assert_eq!(count(&fake, "call swept.Delete"), 0, "{:?}", fake.log());
    assert_eq!(count(&fake, "call set.Delete"), 1, "{:?}", fake.log());
}

#[test]
fn what_cannot_be_deleted_after_a_failed_sweep_is_named() {
    let mut fake = scripted(Start::Body);
    fake.val("swept", "Status", Value::Int(STATUS_FAILED));
    fake.fail("swept", "Delete", refused);
    fake.fail("set", "Delete", refused);
    let (done, _) = bend(fake);
    let cause = cause(done);
    assert!(cause.contains("deleting it did not fully work"), "{cause}");
    assert!(cause.contains("the failed sweep stays in the feature list"), "{cause}");
    assert!(cause.contains("the path's profile stays in the document"), "{cause}");
}

#[test]
fn a_joint_that_cannot_be_tied_ends_the_call_before_the_add() {
    let mut fake = scripted(Start::NewPart);
    fake.fail("prels", "AddKeypoint", refused);
    let (done, fake) = bend(fake);
    let cause = cause(done);
    assert!(cause.contains("the ends of path elements 1 and 2 could not be tied"), "{cause}");
    assert!(cause.contains("nothing was swept; the path's profile was deleted again"), "{cause}");
    assert_eq!(count(&fake, "call models.AddSweptProtrusion"), 0, "{:?}", fake.log());
    assert_eq!(count(&fake, "call set.Delete"), 1, "{:?}", fake.log());
}

#[test]
fn a_refused_tangent_relation_is_reported_and_the_sweep_goes_on() {
    let mut fake = scripted(Start::NewPart);
    fake.fail("prels", "AddTangent", refused);
    let (done, fake) = bend(fake);
    let refused = done.unwrap().tangents_refused;
    assert_eq!(refused.len(), 3, "{refused:?}");
    assert!(refused[1].starts_with("path elements 2 and 3: "), "{refused:?}");
    assert_eq!(count(&fake, "call models.AddSweptProtrusion"), 1);
}

#[test]
fn a_path_solid_edge_does_not_take_is_deleted_and_nothing_is_swept() {
    let mut fake = scripted(Start::NewPart);
    fake.val("path", "End", Value::Int(-103));
    let (done, fake) = bend(fake);
    let cause = cause(done);
    assert!(cause.contains("Profile.End answered -103 for the path"), "{cause}");
    assert!(cause.contains("the path's profile was deleted again"), "{cause}");
    assert_eq!(count(&fake, "call models.AddSweptProtrusion"), 0, "{:?}", fake.log());
}

#[test]
fn a_refused_add_deletes_the_paths_profile_and_has_no_note() {
    for (start, object, member) in
        [(Start::NewPart, "models", "AddSweptProtrusion"), (Start::Body, "sweeps", "Add")]
    {
        let mut fake = scripted(start);
        fake.fail(object, member, refused);
        let (done, fake) = bend(fake);
        let cause = cause(done);
        assert!(cause.contains("nothing was swept; the path's profile was deleted"), "{cause}");
        assert!(!cause.contains(FEATURE_ADDED) && !cause.contains(FEATURE_MAY_BE_ADDED), "{cause}");
        assert_eq!(count(&fake, "call set.Delete"), 1, "{:?}", fake.log());
    }
}

#[test]
fn an_add_that_times_out_says_the_feature_may_be_there_and_deletes_nothing() {
    for (start, object, member) in
        [(Start::NewPart, "models", "AddSweptProtrusion"), (Start::Body, "sweeps", "Add")]
    {
        let mut fake = scripted(start);
        fake.fail(object, member, timeout);
        let (done, fake) = bend(fake);
        let e = done.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout, "{e}");
        assert!(e.to_string().contains(FEATURE_MAY_BE_ADDED), "{e}");
        assert_eq!(count(&fake, "call set.Delete"), 0, "{:?}", fake.log());
    }
}

#[test]
fn a_failure_after_the_add_says_the_feature_was_added() {
    for (object, member) in [("swept", "Status"), ("view", "Fit")] {
        let (mut fake, mut registry) = ready(scripted(Start::Body));
        fake.fail(object, member, timeout);
        let spec = spec_along(s_bend());
        let e = step(&fake, &mut registry, |r, g| sweep(r, g, &spec)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Timeout, "{object}.{member}: {e}");
        assert!(e.to_string().contains(FEATURE_ADDED), "{object}.{member}: {e}");
        assert_eq!(count(&fake, "call sweeps.Add("), 1, "{:?}", fake.log());
    }
}

#[test]
fn an_unknown_document_or_section_sends_nothing() {
    for (document, section) in [(DocId(9), SKETCH), (DOC, SketchId(9))] {
        let (fake, mut registry) = ready(scripted(Start::NewPart));
        let mut spec = spec_along(s_bend());
        (spec.document, spec.section) = (document, section);
        let e = step(&fake, &mut registry, |r, g| sweep(r, g, &spec)).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound, "{e}");
        assert!(!changed(&fake), "{:?}", fake.log());
    }
}
