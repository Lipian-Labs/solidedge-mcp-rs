// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the suppress backend call (`se_feature_suppress`) against the Solid Edge
//! running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_suppress_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document and builds a test block in it,
//! 40 x 30 x 20 mm, with one 6 mm hole through all. It suppresses the hole by hand and
//! compares the volume with the solid block's, and brings it back. Then it adds the variable
//! NoHole, gives the hole's suppress variable the formula `NoHole`, and changes NoHole to 1 and
//! back to 0, comparing the volume each time. With the formula present it checks that a state
//! by hand is refused and that the formula survived, that a formula with a unit inside (over
//! a new variable Width) is refused by Solid Edge, and that an empty formula removes the
//! formula and keeps the state.
//! It leaves that one new, unsaved part open in Solid Edge; close it without saving. Each COM
//! call times out after 30 s; on any error the test stops at once without retrying. When Solid
//! Edge is not running it says so and passes.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::formula::FormulaRefusal;
use solidedge_mcp::backend::variable_set::{Change, ValueUnits};
use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocId, Element, ErrorKind, ExtrudeSpec, FeatureStatus,
    HoleExtent, HoleKind, HoleOptions, HoleShape, HoleSpec, Point, Side, SketchDone, SketchSpec,
    SuppressChange, SuppressDone, SuppressRefusal, SuppressResult, SuppressSpec, Units,
    VariableSetSpec,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The block: half its length and width, and its height (millimetres).
const HALF_X: f64 = 20.0;
const HALF_Y: f64 = 15.0;
const HEIGHT: f64 = 20.0;
/// The hole's diameter (millimetres).
const HOLE_DIAMETER: f64 = 6.0;
/// The relative difference allowed between the block's measured and calculated volume.
const BLOCK_TOLERANCE: f64 = 1e-6;
/// The difference allowed between two volumes that should be the same (cubic metres).
const VOLUME_TOLERANCE_M3: f64 = 1e-12;
/// The variable that switches the hole.
const SWITCH: &str = "NoHole";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// Millimetres as metres.
    pub(crate) fn metres(mm: f64) -> f64 {
        mm * Units::Millimetre.metres()
    }

    /// A point given in millimetres.
    pub(crate) fn mm(x: f64, y: f64) -> Point {
        Point { x: metres(x), y: metres(y) }
    }

    /// A rectangle from `(x1, y1)` to `(x2, y2)` (millimetres) as four lines.
    pub(crate) fn rectangle(x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<Element> {
        let corners = [mm(x1, y1), mm(x2, y1), mm(x2, y2), mm(x1, y2)];
        let next = corners.iter().cycle().skip(1);
        corners.iter().zip(next).map(|(&start, &end)| Element::Line { start, end }).collect()
    }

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

    /// The solid block's volume, checked against the calculated one (cubic metres).
    pub(crate) fn block(backend: &ComBackend, doc: DocId) -> f64 {
        let outline = rectangle(-HALF_X, -HALF_Y, HALF_X, HALF_Y);
        let spec = SketchSpec::new(doc, 1, outline, None).unwrap();
        let done: SketchDone = timed("sketch (block)", || backend.sketch(&spec));
        let sketch = done.id.unwrap_or_else(|| panic!("Profile.End answered {}", done.status));
        let distance = metres(HEIGHT);
        let spec =
            ExtrudeSpec { document: doc, sketch, extent: distance.into(), side: Side::Right };
        let done = timed("extrude (block)", || backend.extrude(&spec));
        let volume = done.volume.expect("the block's volume");
        let expected = 4.0 * metres(HALF_X) * metres(HALF_Y) * distance;
        assert!((volume - expected).abs() <= expected * BLOCK_TOLERANCE, "{volume} m^3");
        volume
    }

    /// One hole through the block: its feature name and the volume left (cubic metres).
    pub(crate) fn hole(backend: &ComBackend, doc: DocId) -> (String, f64) {
        let diameter = metres(HOLE_DIAMETER);
        let shape = HoleShape { diameter, kind: HoleKind::Simple, extent: HoleExtent::ThroughAll };
        let centres = vec![mm(-12.0, -6.0)];
        let (plane, side, units) = (1, Side::Right, Units::Millimetre);
        let options = HoleOptions::default();
        let spec = HoleSpec { document: doc, plane, side, centres, shape, options, units };
        let spec = spec.checked().unwrap();
        let done = timed("hole", || backend.hole(&spec));
        let made = done.holes.first().expect("one hole");
        assert_eq!(made.status, Some(FeatureStatus::Ok), "{made:?}");
        let name = made.name.clone().expect("the hole's name");
        (name, made.volume_after.expect("the volume with the hole"))
    }

    /// One suppress call on `feature`, printed.
    pub(crate) fn suppress(
        backend: &ComBackend,
        target: (DocId, &str),
        change: SuppressChange,
    ) -> SuppressDone {
        let (doc, feature) = target;
        let spec = SuppressSpec::new(doc, feature, change).unwrap();
        let label = format!("suppress {:?}", spec.change);
        let done = timed(&label, || backend.feature_suppress(&spec));
        println!("  before {:?}, scan {:?}, outcome {:?}", done.before, done.scan, done.outcome);
        done
    }

    /// The change went through and left no feature in trouble.
    pub(crate) fn changed(label: &str, done: SuppressDone) -> SuppressResult {
        let result = done.outcome.unwrap_or_else(|r| panic!("{label}: refused {r:?}"));
        assert!(result.troubled.is_empty(), "{label}: in trouble {:?}", result.troubled);
        assert!(result.features_read, "{label}: the feature list was not read");
        result
    }

    /// Give the variable `name` a value (added when new) and return the body's volume
    /// afterwards.
    pub(crate) fn set(backend: &ComBackend, doc: DocId, name: &str, change: Change) -> f64 {
        let label = format!("set {name} to {}", change.text());
        let spec = VariableSetSpec::new(doc, name, change).unwrap();
        let done = timed(&label, || backend.variable_set(&spec));
        let result = done.outcome.unwrap_or_else(|r| panic!("{label}: refused {r:?}"));
        assert!(result.failed.is_empty(), "{label}: failed {:?}", result.failed);
        result.volume_after.expect("a body volume")
    }

    /// Set the switch variable to `value` and return the body's volume afterwards.
    pub(crate) fn switch(backend: &ComBackend, doc: DocId, value: f64) -> f64 {
        set(backend, doc, SWITCH, Change::Value { value, units: ValueUnits::Scalar })
    }

    /// Check that `volume` is `expected` (cubic metres).
    pub(crate) fn assert_volume(label: &str, volume: Option<f64>, expected: f64) {
        let volume = volume.unwrap_or_else(|| panic!("{label}: no body volume"));
        println!("  {label}: {volume:.9e} m^3 (expected {expected:.9e})");
        assert!((volume - expected).abs() <= VOLUME_TOLERANCE_M3, "{label}: {volume} m^3");
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn a_hole_is_suppressed_by_hand_and_by_a_variable_and_a_state_over_a_formula_is_refused() {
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
    let solid = block(&backend, doc);
    let (name, measured) = hole(&backend, doc);
    // The expected volume comes from the geometry, not from what the hole call answered.
    let radius = metres(HOLE_DIAMETER) / 2.0;
    let with_hole = solid - std::f64::consts::PI * radius * radius * metres(HEIGHT);
    assert_volume("with the hole", Some(measured), with_hole);
    let target = (doc, name.as_str());

    // By hand: suppressed, the block is solid again; brought back, the hole is there again.
    let done = suppress(&backend, target, SuppressChange::State(true));
    assert_eq!(done.feature, name);
    assert_eq!(done.before.is_suppressed(), Some(false));
    let result = changed("suppress by hand", done);
    assert_eq!(result.after.status, Some(FeatureStatus::Suppressed));
    assert_volume("suppressed", result.volume_after, solid);
    let variable = result.variable.expect("the suppress variable");
    assert_eq!((variable.value, variable.formula.as_deref()), (Some(1.0), Some("")));
    let result = changed("bring back", suppress(&backend, target, SuppressChange::State(false)));
    assert_eq!(result.after.status, Some(FeatureStatus::Ok));
    assert_volume("brought back", result.volume_after, with_hole);

    // Driven: the suppress variable follows NoHole, and NoHole switches the hole.
    assert!((switch(&backend, doc, 0.0) - with_hole).abs() <= VOLUME_TOLERANCE_M3);
    let result = changed("formula", suppress(&backend, target, SuppressChange::formula(SWITCH)));
    let formula = result.variable.and_then(|v| v.formula).unwrap_or_default();
    assert_eq!(formula.trim(), SWITCH);
    assert!(result.uses.iter().any(|u| u.name == SWITCH), "{:?}", result.uses);
    assert_volume("following NoHole = 0", result.volume_after, with_hole);
    assert!((switch(&backend, doc, 1.0) - solid).abs() <= VOLUME_TOLERANCE_M3);

    // A state by hand would remove the formula, so it is refused; the formula still works.
    let done = suppress(&backend, target, SuppressChange::State(false));
    assert!(matches!(done.outcome, Err(SuppressRefusal::HasFormula(_))), "{:?}", done.outcome);
    assert!((switch(&backend, doc, 0.0) - with_hole).abs() <= VOLUME_TOLERANCE_M3);

    // A unit inside a formula is refused by Solid Edge, which keeps the old formula.
    let width = Change::Value { value: 2.0 * HALF_X, units: ValueUnits::Millimetre };
    set(&backend, doc, "Width", width);
    let unit = SuppressChange::formula("IF(Width < 25 mm, 1, 0)");
    let done = suppress(&backend, target, unit);
    let refused = Err(SuppressRefusal::SolidEdge(FormulaRefusal::UnknownName));
    assert_eq!(done.outcome, refused);

    // An empty formula removes the formula and keeps the state.
    let result = changed("clear", suppress(&backend, target, SuppressChange::formula("")));
    assert_eq!(result.variable.and_then(|v| v.formula).as_deref(), Some(""));
    assert_eq!(result.after.is_suppressed(), Some(false));
    assert_volume("formula removed", result.volume_after, with_hole);
    // Kept by the registry: the document and the block's profile.
    assert_eq!(backend.live_handles().unwrap(), Some(2));
}
