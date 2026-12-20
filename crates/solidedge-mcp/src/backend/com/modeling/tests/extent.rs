// SPDX-License-Identifier: MIT OR Apache-2.0
//! Through-all and through-next extrusions against the scripted double (issue 108): each add
//! call with its arguments, the status and extent type read from the feature the add answered,
//! a feature that failed deleted again with the sketch left alone, a volume that did not
//! change, a delete that is refused, and the first feature of a part. The failed path is
//! covered here only: the real test cannot make one (see `tests/live_cutouts_real/extents.rs`).

use se_com::automation::Value;

use super::cutout::{body, try_cut};
use super::fake::{Fake, refused, timeout};
use super::volume::outputs;
use super::{DOC, SKETCH, STATUS_OK, changed, model, position, sketched, step};
use crate::backend::com::modeling::volume::PHYSICAL_PROPERTIES;
use crate::backend::com::modeling::{Registry, extrude};
use crate::backend::modeling::{Extent, ExtrudeSpec, FEATURE_ADDED, FeatureDone, Side};
use crate::backend::{BackendError, ErrorKind};

/// The status of a feature that failed.
const STATUS_FAILED: i64 = 1_216_476_311;
/// The body's volume before every scripted add, and after one that worked (cubic metres).
const BEFORE: f64 = 2.5e-6;
const AFTER: f64 = 2.75e-6;

/// One through extrusion: what is asked, and what is expected, written by hand.
struct Case {
    /// A cutout, else a protrusion.
    cut: bool,
    /// The extent asked.
    extent: Extent,
    /// The side asked.
    side: Side,
    /// The scripted collection and its member.
    add: (&'static str, &'static str),
    /// The scripted feature the add answers.
    object: &'static str,
    /// The add call as logged.
    sent: &'static str,
    /// The method the answer names.
    method: &'static str,
    /// The `ExtentType` the scripted feature reads.
    read: i64,
    /// The feature as the error names it, and the side.
    named: (&'static str, &'static str),
    /// The delete as an error names it.
    delete: &'static str,
}

/// A protrusion and a cutout, each through next and through all, to either side.
fn cases() -> [Case; 4] {
    [
        Case {
            cut: false,
            extent: Extent::ThroughNext,
            side: Side::Right,
            add: ("protrusions", "AddThroughNext"),
            object: "protrusion",
            sent: "call protrusions.AddThroughNext(profile,1,2)",
            method: "ExtrudedProtrusions.AddThroughNext",
            read: 14,
            named: ("through next protrusion", "right"),
            delete: "ExtrudedProtrusion.Delete",
        },
        Case {
            cut: false,
            extent: Extent::ThroughAll,
            side: Side::Left,
            add: ("protrusions", "AddThroughAll"),
            object: "protrusion",
            sent: "call protrusions.AddThroughAll(profile,1,1)",
            method: "ExtrudedProtrusions.AddThroughAll",
            read: 16,
            named: ("through all protrusion", "left"),
            delete: "ExtrudedProtrusion.Delete",
        },
        Case {
            cut: true,
            extent: Extent::ThroughNext,
            side: Side::Left,
            add: ("cutouts", "AddThroughNext"),
            object: "cutout",
            sent: "call cutouts.AddThroughNext(profile,1,1)",
            method: "ExtrudedCutouts.AddThroughNext",
            read: 14,
            named: ("through next cutout", "left"),
            delete: "ExtrudedCutout.Delete",
        },
        Case {
            cut: true,
            extent: Extent::ThroughAll,
            side: Side::Right,
            add: ("cutouts", "AddThroughAll"),
            object: "cutout",
            sent: "call cutouts.AddThroughAll(profile,1,2)",
            method: "ExtrudedCutouts.AddThroughAll",
            read: 16,
            named: ("through all cutout", "right"),
            delete: "ExtrudedCutout.Delete",
        },
    ]
}

/// A part with a body whose add of `case` answers a good feature and changes the volume.
fn scripted(case: &Case) -> Fake {
    let mut f = if case.cut { body() } else { model() };
    f.val("models", "Count", Value::Int(1));
    f.obj(case.add.0, case.add.1, case.object);
    f.effect(case.add, ("body", "Volume"), Value::Float(AFTER));
    f.val(case.object, "Status", Value::Int(STATUS_OK));
    f.val(case.object, "ExtentType", Value::Int(case.read));
    f.val(case.object, "Delete", Value::Empty);
    f
}

/// [`scripted`] whose volume is computed, so read accurately, and stays [`BEFORE`].
fn unchanged(case: &Case) -> Fake {
    let mut f = scripted(case);
    f.no_effects_on(case.add.0);
    f.val("model", PHYSICAL_PROPERTIES, outputs(Value::Float(BEFORE), 0));
    f
}

/// Run `case` as the backend does.
fn run(case: &Case, fake: &Fake, registry: &mut Registry) -> Result<FeatureDone, BackendError> {
    if case.cut {
        return try_cut(fake, registry, case.extent, case.side).map(|done| done.feature);
    }
    let spec = ExtrudeSpec { document: DOC, sketch: SKETCH, extent: case.extent, side: case.side };
    step(fake, registry, |r, g| extrude(r, g, &spec))
}

/// The cause of the failure `case` ends with on `fake`, and the call's log.
fn failure(case: &Case, fake: &Fake) -> (String, Vec<String>) {
    let mut registry = sketched(fake, false);
    let err = run(case, fake, &mut registry).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert_eq!(registry.view().sketches.len(), 1, "the sketch stays registered");
    assert_eq!(fake.live_names(), ["doc", "profile"]);
    (cause.clone(), fake.log())
}

/// How many lines of `log` are `line`.
fn count(log: &[String], line: &str) -> usize {
    log.iter().filter(|l| *l == line).count()
}

#[test]
fn each_through_extent_sends_its_own_call_and_reads_the_feature_back() {
    for case in cases() {
        let fake = scripted(&case);
        let mut registry = sketched(&fake, false);
        let done = run(&case, &fake, &mut registry).unwrap();
        assert_eq!((done.method, done.extent_type), (case.method, Some(case.read)));
        let log = fake.log();
        let sent = position(&log, case.sent);
        let status = position(&log, &format!("get {}.Status", case.object));
        let extent = position(&log, &format!("get {}.ExtentType", case.object));
        let hidden = position(&log, "put profile.Visible=false");
        assert!(sent < status && status < extent && extent < hidden, "{log:?}");
        let adds = log.iter().filter(|l| l.starts_with(&format!("call {}.", case.add.0)));
        assert_eq!(adds.count(), 1, "{log:?}");
        assert!(!log.iter().any(|l| l.contains("Delete")), "{log:?}");
        assert_eq!(fake.live_names(), ["doc", "profile"]);
    }
}

#[test]
fn a_feature_that_failed_is_deleted_again_and_the_sketch_is_left_alone() {
    for case in cases() {
        let mut fake = scripted(&case);
        fake.val(case.object, "Status", Value::Int(STATUS_FAILED));
        let (cause, log) = failure(&case, &fake);
        let said = format!(
            "Solid Edge made the {} with no error, but it failed (its status reads failed): \
             nothing lies ahead of the profile on its {} side (try the other `side`), so it was \
             deleted again. The sketch was not changed",
            case.named.0, case.named.1
        );
        assert_eq!(cause, said);
        assert!(!cause.contains(FEATURE_ADDED), "{cause}");
        // The delete is the last thing sent: the profile is not hidden, the window not framed.
        let deleted = format!("call {}.Delete", case.object);
        assert_eq!(count(&log, &deleted), 1, "{log:?}");
        assert_eq!(log.last(), Some(&deleted), "{log:?}");
        assert!(position(&log, case.sent) < position(&log, &deleted), "{log:?}");
    }
}

#[test]
fn an_accurate_volume_that_did_not_change_deletes_the_feature() {
    for case in cases() {
        let (cause, log) = failure(&case, &unchanged(&case));
        assert!(cause.contains("it failed (the body's volume did not change)"), "{cause}");
        assert!(cause.contains("so it was deleted again"), "{cause}");
        assert_eq!(count(&log, &format!("call {}.Delete", case.object)), 1, "{log:?}");
    }
}

#[test]
fn an_approximate_volume_alone_does_not_delete_an_ok_feature() {
    for case in cases() {
        let mut fake = scripted(&case);
        fake.no_effects_on(case.add.0);
        let mut registry = sketched(&fake, false);
        let done = run(&case, &fake, &mut registry).unwrap();
        assert_eq!(done.extent_type, Some(case.read));
        assert!(!fake.log().iter().any(|l| l.contains("Delete")), "{:?}", fake.log());
    }
}

#[test]
fn a_refused_delete_says_the_failed_feature_stays() {
    for case in cases() {
        let mut fake = scripted(&case);
        fake.val(case.object, "Status", Value::Int(STATUS_FAILED));
        fake.fail(case.object, "Delete", refused);
        let (cause, _) = failure(&case, &fake);
        let kept = format!(
            "and deleting it did not work, so it stays in the feature list ({} failed",
            case.delete
        );
        assert!(cause.contains(&kept), "{cause}");
        assert!(!cause.contains("so it was deleted again"), "{cause}");
    }
}

#[test]
fn an_error_while_checking_the_new_feature_says_it_was_added() {
    for case in cases() {
        for member in ["Status", "Delete"] {
            let mut fake = scripted(&case);
            fake.val(case.object, "Status", Value::Int(STATUS_FAILED));
            fake.fail(case.object, member, timeout);
            let mut registry = sketched(&fake, false);
            let err = run(&case, &fake, &mut registry).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Timeout, "{member}: {err}");
            assert!(err.to_string().contains(FEATURE_ADDED), "{member}: {err}");
            assert_eq!(count(&fake.log(), case.sent), 1, "{member}");
        }
    }
}

#[test]
fn a_failed_feature_is_deleted_without_reading_its_extent_type() {
    for case in cases() {
        let mut fake = scripted(&case);
        fake.val(case.object, "Status", Value::Int(STATUS_FAILED));
        fake.fail(case.object, "ExtentType", timeout);
        let (cause, log) = failure(&case, &fake);
        assert!(cause.contains("so it was deleted again"), "{cause}");
        assert_eq!(count(&log, &format!("get {}.ExtentType", case.object)), 0, "{log:?}");
    }
}

#[test]
fn a_refused_add_fails_with_nothing_read_or_deleted() {
    for case in cases() {
        let mut fake = scripted(&case);
        fake.fail(case.add.0, case.add.1, refused);
        let (cause, log) = failure(&case, &fake);
        assert!(cause.starts_with(&format!("{} failed", case.method)), "{cause}");
        assert_eq!(log.last().map(String::as_str), Some(case.sent), "{log:?}");
    }
}

#[test]
fn the_first_feature_of_a_part_needs_a_distance() {
    for (extent, named) in [
        (Extent::ThroughNext, "a body in doc-1 for a through next extrusion to end on"),
        (Extent::ThroughAll, "a body in doc-1 for a through all extrusion to end on"),
    ] {
        let fake = model();
        let mut registry = sketched(&fake, false);
        let spec = ExtrudeSpec { document: DOC, sketch: SKETCH, extent, side: Side::Right };
        let err = step(&fake, &mut registry, |r, g| extrude(r, g, &spec)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
        let text = err.to_string();
        assert!(text.contains(named), "{text}");
        assert!(text.contains("the first feature of a part needs a `distance`"), "{text}");
        assert!(!changed(&fake), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc", "profile"]);
    }
}
