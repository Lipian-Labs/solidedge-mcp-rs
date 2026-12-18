// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the sweep backend call (`se_sweep`) against the Solid Edge running on this
//! machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_sweep_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document, draws a circle of 4 mm
//! radius on plane 2 and sweeps it along an S-bend on plane 1 (line 30 mm, two quarter arcs
//! of 20 mm radius, line 30 mm). The body's volume is compared with the circle's area times
//! the path's length. Then it creates a second part with the same circle on plane 3 and
//! checks that the sweep is refused before anything is sent. It leaves those two new, unsaved
//! parts open in Solid Edge (the backend closes nothing); close them without saving. Each COM
//! call times out after 30 s; on any error the test stops at once without retrying. When
//! Solid Edge is not running it says so and passes.

use std::f64::consts::PI;
use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocId, Element, ErrorKind, FeatureStatus, PathInput, Point,
    SectionSketch, SketchDone, SketchId, SketchSpec, SweepSpec, Units,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The section's radius (millimetres).
const RADIUS: f64 = 4.0;
/// The length of each straight end of the path and the radius of its two arcs (millimetres).
const STRAIGHT: f64 = 30.0;
const BEND: f64 = 20.0;
/// The relative difference allowed between the swept volume and area times length: the
/// S-bend was measured to agree to six places.
const SWEEP_TOLERANCE: f64 = 1e-6;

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

    /// The S-bend: it starts at the origin along x, turns a quarter left, a quarter back, and
    /// ends along x.
    pub(crate) fn s_bend() -> Vec<Element> {
        let (a, b) = (STRAIGHT, STRAIGHT + BEND);
        let c = b + BEND;
        vec![
            Element::Line { start: mm(0.0, 0.0), end: mm(a, 0.0) },
            Element::Arc { centre: mm(a, BEND), start: mm(a, 0.0), end: mm(b, BEND) },
            Element::Arc { centre: mm(c, BEND), start: mm(c, 2.0 * BEND), end: mm(b, BEND) },
            Element::Line { start: mm(c, 2.0 * BEND), end: mm(c + STRAIGHT, 2.0 * BEND) },
        ]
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

    /// The section: a circle of [`RADIUS`] around the origin of `plane` in `doc`, as the
    /// backend knows it afterwards.
    pub(crate) fn section(backend: &ComBackend, doc: DocId, plane: u8) -> SectionSketch {
        let circle = Element::Circle { centre: mm(0.0, 0.0), radius: metres(RADIUS) };
        let spec = SketchSpec::new(doc, plane, vec![circle], None).unwrap();
        let label = format!("sketch (section on plane {plane})");
        let done: SketchDone = timed(&label, || backend.sketch(&spec));
        println!("  refused: {:?}", done.constraints.relations_refused);
        let id: SketchId =
            done.id.unwrap_or_else(|| panic!("{label}: Profile.End answered {}", done.status));
        let known = backend.section_sketches();
        *known.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} is not known"))
    }

    /// The S-bend on plane 1, as the tool takes it.
    pub(crate) fn path() -> PathInput {
        PathInput { plane: 1, elements: s_bend(), units: Units::Millimetre }
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates two new parts and leaves them open, unsaved"]
fn a_circle_swept_along_an_s_bend_has_area_times_length_and_a_wrong_plane_is_refused() {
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

    // The section on plane 2, square to a path that leaves along x on plane 1.
    let circle = section(&backend, doc, 2);
    assert_eq!((circle.plane, circle.loops), (2, 1));
    let spec = SweepSpec::new(doc, circle, path()).unwrap();
    assert_eq!(spec.joints.len(), 3);
    assert!(spec.corners().is_empty(), "{:?}", spec.joints);
    let done = timed("sweep (S-bend)", || backend.sweep(&spec));
    let entry = done.feature.feature.as_ref().expect("the swept feature's entry");
    println!(
        "  {:?}, status {:?}, volume {:?} m^3, shells {:?}, tangents refused {:?}",
        entry.name, entry.status, done.feature.volume, done.feature.shells, done.tangents_refused
    );
    assert_eq!(entry.status, Some(FeatureStatus::Ok));
    assert!(!done.had_body);
    assert!(done.tangents_refused.is_empty(), "{:?}", done.tangents_refused);
    let volume = done.feature.volume.expect("the swept body's volume");
    let expected = PI * metres(RADIUS) * metres(RADIUS) * spec.length;
    assert!(
        (volume - expected).abs() <= expected * SWEEP_TOLERANCE,
        "{volume} m^3, expected {expected} m^3"
    );
    assert_eq!(done.feature.shells, Some(1));
    // Kept by the registry: the document and the section's profile.
    assert_eq!(backend.live_handles().unwrap(), Some(2));

    // A second part with the section on plane 3: refused before anything is sent.
    let second = timed("part_new (second)", || backend.part_new()).id;
    let circle = section(&backend, second, 3);
    let handles = backend.live_handles().unwrap();
    let refused = SweepSpec::new(second, circle, path()).expect_err("a section on plane 3");
    println!("refused: {refused}");
    assert!(refused.contains("which takes a section on plane 2"), "{refused}");
    assert_eq!(backend.live_handles().unwrap(), handles);
}
