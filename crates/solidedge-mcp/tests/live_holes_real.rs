// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the hole backend call (`se_hole`) against the Solid Edge running on this
//! machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document and builds a test block in it,
//! 40 x 30 x 20 mm centred on the z axis, then places four holes from the block's base plane:
//! a 6 mm hole through all, a 6 mm hole to the next face (in a plain block the far face, so it
//! removes the same: measured 565.487 mm^3), a 5 mm hole 10 mm deep with a 9 mm counterbore
//! 3 mm deep, and a 5 mm hole through all with a 10 mm countersink of 90 degrees. Each volume
//! removed is
//! compared with the calculated one. Last it asks for a hole off the block and checks that the
//! miss is an error and leaves no handle behind. It leaves that one new, unsaved part open in
//! Solid Edge; close it without saving. Each COM call times out after 30 s; on any error the
//! test stops at once without retrying. When Solid Edge is not running it says so and passes.
//!
//! The tapped part (`live_holes_real/tapped.rs`) creates another part with the same block and
//! a tapped hole in it, and closes it without saving; see there. The options part
//! (`live_holes_real/options.rs`) does the same in two more parts for chamfers, a
//! counterdrill, a depth to the tip, the cut diameter and a thread clearance, the
//! tolerances part (`live_holes_real/tolerances.rs`) in one more for tolerances, the
//! tapered part (`live_holes_real/tapered.rs`) in one more for tapered holes, the pipe
//! part (`live_holes_real/pipe.rs`) in one more for pipe thread sizes, and the from/to part
//! (`live_holes_real/from_to.rs`) in three more for holes between two planes.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocId, Element, ErrorKind, ExtrudeSpec, FeatureStatus,
    HoleDone, HoleExtent, HoleKind, HoleOptions, HoleShape, HoleSpec, Located, Point, Side,
    SketchDone, SketchId, SketchSpec, Units,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// Held by the one test that is driving Solid Edge: each makes its own part and works on the
/// active document, so two at once would take each other's.
static TURN: Mutex<()> = Mutex::new(());

/// Wait for this test's turn with Solid Edge; a test that failed before does not block it.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
/// The block: half its length and width, and its height (millimetres).
const HALF_X: f64 = 20.0;
const HALF_Y: f64 = 15.0;
const HEIGHT: f64 = 20.0;
/// The relative difference allowed between the block's measured and calculated volume.
const BLOCK_TOLERANCE: f64 = 1e-6;
/// The difference allowed between a hole's measured and calculated removal (cubic metres).
const HOLE_TOLERANCE_M3: f64 = 1e-12;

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

    /// A sketch's id, checked to have nothing refused.
    pub(crate) fn sketch(backend: &ComBackend, label: &str, spec: &SketchSpec) -> SketchId {
        let done: SketchDone = timed(label, || backend.sketch(spec));
        let c = &done.constraints;
        assert!(c.relations_refused.is_empty(), "{label}: refused {:?}", c.relations_refused);
        assert!(c.dimensions_refused.is_empty(), "{label}: refused {:?}", c.dimensions_refused);
        done.id.unwrap_or_else(|| panic!("{label}: Profile.End answered {}", done.status))
    }

    /// The test block in `doc`, on plane 1 and extruded to its right (+z), its volume checked;
    /// answers its height (metres).
    pub(crate) fn block(backend: &ComBackend, doc: DocId) -> f64 {
        let outline = rectangle(-HALF_X, -HALF_Y, HALF_X, HALF_Y);
        let spec = SketchSpec::new(doc, 1, outline, None).unwrap();
        let block = sketch(backend, "sketch (block)", &spec);
        let height = metres(HEIGHT);
        let (document, distance, side) = (doc, height, Side::Right);
        let spec = ExtrudeSpec { document, sketch: block, extent: distance.into(), side };
        let done = timed("extrude (block)", || backend.extrude(&spec));
        let volume = done.volume.expect("the block's volume");
        let expected = 4.0 * metres(HALF_X) * metres(HALF_Y) * height;
        assert!((volume - expected).abs() <= expected * BLOCK_TOLERANCE, "{volume} m^3");
        height
    }

    /// One hole of `shape` at `centre` (millimetres) on plane 1 of `doc`, into its right side,
    /// without options.
    pub(crate) fn one_hole(doc: DocId, centre: (f64, f64), shape: &HoleShape) -> HoleSpec {
        let centres = vec![mm(centre.0, centre.1)];
        let (plane, side, units, shape) = (1, Side::Right, Units::Millimetre, shape.clone());
        let options = HoleOptions::default();
        HoleSpec { document: doc, plane, side, centres, shape, options, units }.checked().unwrap()
    }

    /// Check one placed hole: its status, and the volume removed against `expected` (cubic
    /// metres).
    pub(crate) fn check_hole(label: &str, done: &HoleDone, expected: f64) {
        assert_eq!(done.holes.len(), 1, "{label}");
        let hole = &done.holes[0];
        println!(
            "  {:?}, status {:?}, depth {:?}, volume {:?} -> {:?} m^3, shells {:?}",
            hole.name, hole.status, hole.depth, done.volume_before, hole.volume_after, done.shells
        );
        println!("  x {:?}, y {:?}", hole.x, hole.y);
        assert_eq!(hole.status, Some(FeatureStatus::Ok), "{label}");
        let removed = done.removed_by(0).unwrap();
        assert!(
            (removed - expected).abs() <= HOLE_TOLERANCE_M3,
            "{label}: removed {removed} m^3, expected {expected} m^3"
        );
        assert_eq!(done.shells, Some(1), "{label}");
    }

    /// Whether a coordinate got a driving dimension with a name.
    pub(crate) fn is_driven(located: &Located) -> bool {
        matches!(located, Located::Driven { variable: Some(_), .. })
    }
}

use support::*;

#[cfg(test)]
#[path = "live_holes_real/from_to.rs"]
mod from_to;
#[cfg(test)]
#[path = "live_holes_real/options.rs"]
mod options;
#[cfg(test)]
#[path = "live_holes_real/pipe.rs"]
mod pipe;
#[cfg(test)]
#[path = "live_holes_real/tapered.rs"]
mod tapered;
#[cfg(test)]
#[path = "live_holes_real/tapped.rs"]
mod tapped;
#[cfg(test)]
#[path = "live_holes_real/tolerances.rs"]
mod tolerances;

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn a_block_gets_a_through_a_counterbored_and_a_countersunk_hole_and_a_miss_is_an_error() {
    let _turn = one_at_a_time();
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
    let height = block(&backend, doc);

    // A simple hole through all and one to the next face, off both axes: both coordinates are
    // driven. In a plain block the next face is the far one, so both remove the same.
    for (label, extent, centre) in [
        ("hole (through all)", HoleExtent::ThroughAll, (-12.0, -6.0)),
        ("hole (through next)", HoleExtent::ThroughNext, (-12.0, 6.0)),
    ] {
        let shape = HoleShape { diameter: metres(6.0), kind: HoleKind::Simple, extent };
        let spec = one_hole(doc, centre, &shape);
        let done = timed(label, || backend.hole(&spec));
        check_hole(label, &done, shape.volume_over(height));
        assert!(is_driven(&done.holes[0].x) && is_driven(&done.holes[0].y), "{:?}", done.holes[0]);
        assert_eq!(done.holes[0].depth, None, "{label}");
    }

    // A counterbored hole with a depth, on the y axis: its x is not driven.
    let kind = HoleKind::Counterbore { diameter: metres(9.0), depth: metres(3.0) };
    let extent = HoleExtent::Finite { depth: metres(10.0), bottom_angle_deg: None };
    let shape = HoleShape { diameter: metres(5.0), kind, extent };
    let spec = one_hole(doc, (0.0, 5.0), &shape);
    let done = timed("hole (counterbore)", || backend.hole(&spec));
    check_hole("counterbored hole", &done, shape.volume().unwrap());
    assert_eq!(done.holes[0].x, Located::OnAxis);
    assert!(is_driven(&done.holes[0].y), "{:?}", done.holes[0].y);
    let depth = done.holes[0].depth.expect("the finite hole's depth");
    assert!((depth - metres(10.0)).abs() <= 1e-9, "{depth} m");

    // A countersunk hole through all, on the x axis: its y is not driven.
    let kind = HoleKind::Countersink { diameter: metres(10.0), angle_deg: 90.0 };
    let shape = HoleShape { diameter: metres(5.0), kind, extent: HoleExtent::ThroughAll };
    let spec = one_hole(doc, (12.0, 0.0), &shape);
    let done = timed("hole (countersink)", || backend.hole(&spec));
    check_hole("countersunk hole", &done, shape.volume_over(height));
    assert!(is_driven(&done.holes[0].x), "{:?}", done.holes[0].x);
    assert_eq!(done.holes[0].y, Located::OnAxis);

    // A miss: a centre off the block. The failed hole is deleted again and named in the error.
    let shape =
        HoleShape { diameter: metres(6.0), kind: HoleKind::Simple, extent: HoleExtent::ThroughAll };
    let spec = one_hole(doc, (60.0, 40.0), &shape);
    let started = Instant::now();
    let err = backend.hole(&spec).expect_err("a hole off the block");
    println!("hole (off the block): {} ms: {err}", started.elapsed().as_millis());
    assert_eq!(err.kind(), ErrorKind::Failed, "{err}");
    assert!(err.to_string().contains("removed no material"), "{err}");
    assert!(err.to_string().contains("were deleted again"), "{err}");
    // Kept by the registry: the document and the block's profile.
    assert_eq!(backend.live_handles().unwrap(), Some(2));
}
