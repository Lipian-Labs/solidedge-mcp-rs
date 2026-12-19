// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the cutout backend calls (`se_cut_extrude`, `se_cut_revolve`) against the
//! Solid Edge running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_cutouts_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document and builds a test block in it,
//! 40 x 30 x 20 mm centred on the z axis, with a 10 mm through hole along that axis and a 2 mm
//! deep ring groove (8 to 10 mm radius) revolved around it in the top face. Each volume is
//! compared with the calculated one. Last it cuts a small circle through all to the left, away
//! from the block, and checks that the miss is seen: Solid Edge makes the cutout with a failed
//! status and no error, and the backend deletes it again and answers an error. It leaves that
//! one new, unsaved part open in Solid Edge; close it without saving. Each COM call times out
//! after 30 s; on any error the test stops at once without retrying. When Solid Edge is not
//! running it says so and passes. The through-next cuts are in `live_cutouts_real/extents.rs`.

use std::f64::consts::PI;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use solidedge_mcp::backend::modeling::angle;
use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec, DocId,
    Element, ErrorKind, ExtrudeSpec, FeatureStatus, Point, Side, SketchDone, SketchId, SketchSpec,
    Units,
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
/// The hole's radius, and the groove's radii and depth (millimetres).
const HOLE: f64 = 5.0;
const GROOVE_IN: f64 = 8.0;
const GROOVE_OUT: f64 = 10.0;
const GROOVE_DEPTH: f64 = 2.0;
/// How far the groove's profile reaches above the top face, so it cuts the face cleanly.
const ABOVE: f64 = 2.0;
/// The relative difference allowed between a measured and a calculated volume.
const VOLUME_TOLERANCE: f64 = 1e-6;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A point given in millimetres.
    pub(crate) fn mm(x: f64, y: f64) -> Point {
        let m = Units::Millimetre.metres();
        Point { x: x * m, y: y * m }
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
        println!(
            "  {} relations, {} dimensions, under-defined {:?}, Profile.End {}",
            c.relations.len(),
            c.dimensions.len(),
            c.under_defined,
            done.status
        );
        assert!(c.relations_refused.is_empty(), "{label}: refused {:?}", c.relations_refused);
        assert!(c.dimensions_refused.is_empty(), "{label}: refused {:?}", c.dimensions_refused);
        done.id.unwrap_or_else(|| panic!("{label}: Profile.End answered {}", done.status))
    }

    /// Millimetres as metres.
    pub(crate) fn metres(mm: f64) -> f64 {
        mm * Units::Millimetre.metres()
    }

    /// Cubic millimetres as cubic metres.
    pub(crate) fn cubic_metres(cubic_mm: f64) -> f64 {
        cubic_mm * Units::Millimetre.metres().powi(3)
    }

    /// Check a cut: its status, and the volume removed against the calculated one.
    pub(crate) fn check_cut(label: &str, done: &CutDone, removed_mm3: f64) {
        let status = done.feature.feature.as_ref().and_then(|f| f.status);
        println!(
            "  {}, status {status:?}, volume {:?} -> {:?} m^3, shells {:?}",
            done.feature.method, done.volume_before, done.feature.volume, done.feature.shells
        );
        assert_eq!(status, Some(FeatureStatus::Ok), "{label}");
        assert_eq!(done.removed_material(), Some(true), "{label}");
        let removed = done.removed().unwrap();
        let expected = cubic_metres(removed_mm3);
        assert!(
            (removed - expected).abs() <= expected * VOLUME_TOLERANCE,
            "{label}: removed {removed} m^3, expected {expected} m^3"
        );
        assert_eq!(done.feature.shells, Some(1), "{label}");
    }

    /// A cut through all from `sketch` to `side`.
    pub(crate) fn through_all(doc: DocId, sketch: SketchId, side: Side) -> CutExtrudeSpec {
        CutExtrudeSpec::new(doc, sketch, CutExtent::ThroughAll, side).unwrap()
    }
}

use support::*;

#[cfg(test)]
#[path = "live_cutouts_real/extents.rs"]
mod extents;

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn a_block_gets_a_through_hole_and_a_revolved_groove_and_a_miss_is_seen() {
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

    // The block, on plane 1 and extruded to its right (+z).
    let outline = rectangle(-HALF_X, -HALF_Y, HALF_X, HALF_Y);
    let spec = SketchSpec::new(doc, 1, outline, None).unwrap();
    let block = sketch(&backend, "sketch 1 (block)", &spec);
    let height = metres(HEIGHT);
    let spec =
        ExtrudeSpec { document: doc, sketch: block, extent: height.into(), side: Side::Right };
    let done = timed("extrude (block)", || backend.extrude(&spec));
    let volume = done.volume.expect("the block's volume");
    let expected = cubic_metres(4.0 * HALF_X * HALF_Y * HEIGHT);
    assert!((volume - expected).abs() <= expected * VOLUME_TOLERANCE, "{volume} m^3");

    // The hole: a circle on plane 1 at the origin, through all to the right.
    let circle = vec![Element::Circle { centre: mm(0.0, 0.0), radius: metres(HOLE) }];
    let hole = sketch(&backend, "sketch 2 (hole)", &SketchSpec::new(doc, 1, circle, None).unwrap());
    let spec = through_all(doc, hole, Side::Right);
    let done = timed("cut through all (hole)", || backend.cut_extrude(&spec));
    check_cut("hole", &done, PI * HOLE * HOLE * HEIGHT);

    // The groove: its section on plane 3 (x along the block, y up), a full turn about the
    // plane's y axis, which is the hole's axis.
    let section = rectangle(GROOVE_IN, HEIGHT - GROOVE_DEPTH, GROOVE_OUT, HEIGHT + ABOVE);
    let axis = Some((mm(0.0, 0.0), mm(0.0, 1.0)));
    let spec = SketchSpec::new(doc, 3, section, axis).unwrap();
    let groove = sketch(&backend, "sketch 3 (groove)", &spec);
    let turn = angle(360.0).unwrap();
    let spec = CutRevolveSpec { document: doc, sketch: groove, angle: turn, side: Side::Right };
    let done = timed("cut revolve (groove)", || backend.cut_revolve(&spec));
    let ring = PI * (GROOVE_OUT * GROOVE_OUT - GROOVE_IN * GROOVE_IN) * GROOVE_DEPTH;
    check_cut("groove", &done, ring);

    // A miss: a small circle cut through all to the left, away from the block. Solid Edge
    // makes the cutout with a failed status and no error; the backend deletes it again.
    let small = vec![Element::Circle { centre: mm(15.0, 10.0), radius: metres(2.0) }];
    let miss = sketch(&backend, "sketch 4 (miss)", &SketchSpec::new(doc, 1, small, None).unwrap());
    let spec = through_all(doc, miss, Side::Left);
    let error = backend.cut_extrude(&spec).expect_err("a cut away from the block");
    println!("cut through all (away from the block): {error}");
    assert_eq!(error.kind(), ErrorKind::Failed);
    let text = error.to_string();
    assert!(text.contains("Solid Edge made the through all cutout with no error"), "{text}");
    assert!(text.contains("so it was deleted again"), "{text}");
    // Kept by the registry: the document, four profiles and the groove's axis.
    assert_eq!(backend.live_handles().unwrap(), Some(6));
}
