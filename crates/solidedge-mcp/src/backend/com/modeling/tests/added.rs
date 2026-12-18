// SPDX-License-Identifier: MIT OR Apache-2.0
//! What an error of a feature tool says about the model (issue 64), for the protrusions and
//! the cutouts: nothing before the add call or for a refused add, that the feature may be
//! there when the add call timed out, and that it was added when a later step failed. The
//! error's kind stays in every case.

use se_com::automation::{AutomationError, Value};

use super::cutout::{body, try_cut, turn};
use super::fake::{Fake, disconnected, refused, timeout};
use super::{IN, extrude_inch, model, revolve_quarter, sketched};
use crate::backend::com::modeling::Registry;
use crate::backend::modeling::{CutExtent, FEATURE_ADDED, FEATURE_MAY_BE_ADDED, Side};
use crate::backend::{BackendError, ErrorKind};

/// One feature tool's call, its answer dropped.
type Tool = fn(&Fake, &mut Registry) -> Result<(), BackendError>;

/// A scripted failure: the object, its member, the error and the kind it becomes.
type Failure = (&'static str, &'static str, fn() -> AutomationError, ErrorKind);

/// A feature tool with the model it runs on.
struct Case {
    /// The scripted Solid Edge.
    fake: fn() -> Fake,
    /// Whether the sketch has an axis.
    axis: bool,
    /// The call.
    tool: Tool,
    /// The object and member of its add call.
    add: (&'static str, &'static str),
}

/// The model with one feature already, so the next goes through the first model.
fn later() -> Fake {
    let mut fake = model();
    fake.val("models", "Count", Value::Int(1));
    fake
}

/// A first and a later protrusion, an extruded and a revolved cutout.
fn cases() -> [Case; 4] {
    [
        Case {
            fake: model,
            axis: false,
            tool: |f: &Fake, r: &mut Registry| extrude_inch(f, r).map(drop),
            add: ("models", "AddFiniteExtrudedProtrusion"),
        },
        Case {
            fake: later,
            axis: true,
            tool: |f: &Fake, r: &mut Registry| revolve_quarter(f, r).map(drop),
            add: ("protrusions", "AddFinite"),
        },
        Case {
            fake: body,
            axis: false,
            tool: |f: &Fake, r: &mut Registry| {
                try_cut(f, r, CutExtent::Finite(IN), Side::Right).map(drop)
            },
            add: ("cutouts", "AddFinite"),
        },
        Case {
            fake: body,
            axis: true,
            tool: |f: &Fake, r: &mut Registry| turn(f, r).map(drop),
            add: ("cutouts", "AddFinite"),
        },
    ]
}

/// Run `case` with a failure scripted once the sketch is there (a sketch frames the window
/// too): the error, checked for its kind, and the call's log.
fn failing(case: &Case, (object, member, error, kind): Failure) -> (BackendError, Vec<String>) {
    let mut fake = (case.fake)();
    let mut registry = sketched(&fake, case.axis);
    fake.fail(object, member, error);
    let e = (case.tool)(&fake, &mut registry).unwrap_err();
    assert_eq!(e.kind(), kind, "{object}.{member}: {e}");
    (e, fake.log())
}

/// Whether `line` of the log is `case`'s add call.
fn is_add(case: &Case, line: &str) -> bool {
    line.starts_with(&format!("call {}.{}(", case.add.0, case.add.1))
}

/// Whether anything that could change the model is in `log`: every call and put does.
fn changed_log(log: &[String]) -> bool {
    log.iter().any(|l| l.starts_with("call ") || l.starts_with("put "))
}

/// Whether `error`'s text holds either note.
fn has_note(error: &BackendError) -> bool {
    let text = error.to_string();
    text.contains(FEATURE_ADDED) || text.contains(FEATURE_MAY_BE_ADDED)
}

#[test]
fn a_failure_before_the_add_has_no_note_and_changes_nothing() {
    let before: [Failure; 2] = [
        ("doc", "Models", refused, ErrorKind::Failed),
        ("models", "Count", timeout, ErrorKind::Timeout),
    ];
    for case in cases() {
        for failure in before {
            let (e, log) = failing(&case, failure);
            assert!(!has_note(&e), "{e}");
            assert!(!changed_log(&log), "{log:?}");
        }
    }
}

#[test]
fn a_refused_add_has_no_note_and_nothing_is_sent_after_it() {
    for case in cases() {
        let (e, log) = failing(&case, (case.add.0, case.add.1, refused, ErrorKind::Failed));
        assert!(!has_note(&e), "{e}");
        assert!(log.last().is_some_and(|l| is_add(&case, l)), "{log:?}");
    }
}

#[test]
fn an_add_that_times_out_says_the_feature_may_be_there() {
    for case in cases() {
        let (e, log) = failing(&case, (case.add.0, case.add.1, timeout, ErrorKind::Timeout));
        let text = e.to_string();
        assert!(text.contains(FEATURE_MAY_BE_ADDED), "{text}");
        assert!(!text.contains(FEATURE_ADDED), "{text}");
        assert!(text.contains("look at se_features before calling again"), "{text}");
        assert!(log.last().is_some_and(|l| is_add(&case, l)), "{log:?}");
    }
}

#[test]
fn a_failure_after_the_add_says_the_feature_was_added() {
    let after: [Failure; 3] = [
        ("view", "Fit", timeout, ErrorKind::Timeout),
        ("feat", "Name", timeout, ErrorKind::Timeout),
        ("view", "ApplyNamedView(iso)", disconnected, ErrorKind::Disconnected),
    ];
    for case in cases() {
        for failure in after {
            let (e, log) = failing(&case, failure);
            let text = e.to_string();
            assert!(text.contains(FEATURE_ADDED), "{text}");
            assert!(!text.contains(FEATURE_MAY_BE_ADDED), "{text}");
            assert_eq!(text.matches("se_features").count(), 1, "{text}");
            assert_eq!(log.iter().filter(|l| is_add(&case, l)).count(), 1, "{log:?}");
        }
    }
}
