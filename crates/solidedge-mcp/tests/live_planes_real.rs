// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the plane backend call (`se_plane`) and a sketch on the plane it makes,
//! against the Solid Edge running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_planes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes or saves a document
//! it did not create: it creates one new part document and extrudes a 40 x 30 mm block 20 mm
//! to the right of plane 1. It adds a reference plane 50 mm to the right of plane 1, 30 mm
//! off the block's face, and names it "Top of post". A 10 x 10 mm square on that plane is
//! extruded 5 mm (the body grows by 500 mm^3), and a second square on the same plane is
//! extruded through next to the left, down to the block (3000 mm^3 more). Then it closes its
//! part without saving. Each COM call times out after 30 s; on any error the test stops at
//! once without retrying, and the part may then stay open: close it without saving. When
//! Solid Edge is not running it says so and passes. The from/to extrusions between two such
//! planes are in `live_planes_real/from_to.rs`, and an angled plane in
//! `live_planes_real/angled.rs`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, DocId, Element, ErrorKind, Extent, ExtrudeSpec,
    FeatureStatus, MadePlane, PlaneId, PlaneSite, PlaneSpec, Point, Side, SketchId, SketchSpec,
    Units,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// One real test at a time: each drives the one Solid Edge of this machine.
static TURN: Mutex<()> = Mutex::new(());
/// The block: its sides on plane 1 and its thickness (millimetres).
const BLOCK: (f64, f64) = (40.0, 30.0);
const THICKNESS: f64 = 20.0;
/// The plane's distance from plane 1 (millimetres), to the side the block was extruded to.
const OFFSET: f64 = 50.0;
/// The name put on the plane.
const NAME: &str = "Top of post";
/// The side of each square post and the length of the finite one (millimetres).
const POST: f64 = 10.0;
const POST_LENGTH: f64 = 5.0;
/// Where each post's square starts on the plane (millimetres): both over the block, apart.
const FIRST_AT: (f64, f64) = (5.0, 5.0);
const SECOND_AT: (f64, f64) = (25.0, 15.0);
/// The difference allowed between a measured and an expected volume (cubic millimetres).
const VOLUME_TOLERANCE: f64 = 0.01;
/// Cubic millimetres per cubic metre.
const MM3_PER_M3: f64 = 1e9;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// Millimetres as metres.
    pub(crate) fn metres(mm: f64) -> f64 {
        mm * Units::Millimetre.metres()
    }

    /// A rectangle `size` millimetres with its lower left corner at `at`.
    pub(crate) fn rectangle(at: (f64, f64), size: (f64, f64)) -> Vec<Element> {
        let p = |x: f64, y: f64| Point { x: metres(at.0 + x), y: metres(at.1 + y) };
        let (w, h) = size;
        let corners = [p(0.0, 0.0), p(w, 0.0), p(w, h), p(0.0, h), p(0.0, 0.0)];
        corners.windows(2).map(|pair| Element::Line { start: pair[0], end: pair[1] }).collect()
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

    /// Draw `spec` and give its sketch id.
    pub(crate) fn drawn(backend: &ComBackend, label: &str, spec: &SketchSpec) -> SketchId {
        let done = timed(label, || backend.sketch(spec));
        println!("  on {:?}, refused: {:?}", done.plane_name, done.constraints.relations_refused);
        done.id.unwrap_or_else(|| panic!("{label}: Profile.End answered {}", done.status))
    }

    /// Extrude `sketch` of `document` and give the body's volume afterwards, in cubic
    /// millimetres.
    pub(crate) fn extruded(
        backend: &ComBackend,
        label: &str,
        (document, sketch, extent, side): (DocId, SketchId, Extent, Side),
    ) -> f64 {
        let spec = ExtrudeSpec { document, sketch, extent, side };
        let done = timed(label, || backend.extrude(&spec));
        let entry = done.feature.as_ref().expect("the feature's entry");
        println!(
            "  {:?}, status {:?}, volume {:?} m^3, shells {:?}",
            entry.name, entry.status, done.volume, done.shells
        );
        assert_eq!(entry.status, Some(FeatureStatus::Ok), "{label}");
        done.volume.expect("the body's volume") * MM3_PER_M3
    }

    /// A square post's sketch on the made plane `plane`, which is parallel to plane 1.
    pub(crate) fn post(document: DocId, plane: PlaneId, at: (f64, f64)) -> SketchSpec {
        SketchSpec::new(document, 1, rectangle(at, (POST, POST)), None).unwrap().on_made(plane)
    }
}

use support::*;

#[cfg(test)]
#[path = "live_planes_real/from_to.rs"]
mod from_to;

#[cfg(test)]
#[path = "live_planes_real/angled.rs"]
mod angled;

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and closes it without saving"]
fn a_plane_off_plane_1_takes_sketches_that_extrude_from_it() {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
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

    // The block: 40 x 30 mm on plane 1, 20 mm to its right.
    let base = SketchSpec::new(doc, 1, rectangle((0.0, 0.0), BLOCK), None).unwrap();
    let base = drawn(&backend, "sketch (block)", &base);
    let thickness = Extent::Finite(metres(THICKNESS));
    let block = extruded(&backend, "extrude (block)", (doc, base, thickness, Side::Right));
    let expected = BLOCK.0 * BLOCK.1 * THICKNESS;
    assert!((block - expected).abs() <= VOLUME_TOLERANCE, "{block} mm^3, expected {expected}");

    // The plane: 50 mm to the right of plane 1, so 30 mm off the block's face.
    let site = PlaneSite::of_base(1).expect("base plane 1");
    let spec = PlaneSpec::new(doc, site, (OFFSET, Units::Millimetre)).unwrap();
    let spec = spec.named(Some(NAME)).unwrap();
    let made = timed("plane", || backend.plane(&spec));
    println!(
        "  made as {:?}, named {:?}, status {:?}, global {:?}, planes {:?} -> {:?}",
        made.made_name, made.name, made.status, made.global, made.count_before, made.count_after
    );
    assert!(made.reads_good(), "{made:?}");
    assert_eq!(made.global, Some(true));
    assert_eq!(made.name.as_deref(), Some(NAME));
    assert_eq!(made.name_refused, None);
    let before = made.count_before.expect("the count before");
    assert_eq!(made.count_after, before.checked_add(1));
    let plane = made.id.expect("the plane's id");
    let known = backend.made_planes();
    let registered = |p: &MadePlane| p.id == plane && p.document == doc && p.base == Some(1);
    assert!(known.iter().any(registered), "{known:?}");

    // A post from the plane, 5 mm to its right: away from the block.
    let first = drawn(&backend, "sketch (first post)", &post(doc, plane, FIRST_AT));
    let length = Extent::Finite(metres(POST_LENGTH));
    let with_first = extruded(&backend, "extrude (5 mm)", (doc, first, length, Side::Right));
    let grown = with_first - block;
    let expected = POST * POST * POST_LENGTH;
    assert!((grown - expected).abs() <= VOLUME_TOLERANCE, "grew {grown} mm^3, not {expected}");

    // A second post from the same plane, through next to its left: down to the block.
    let second = drawn(&backend, "sketch (second post)", &post(doc, plane, SECOND_AT));
    let args = (doc, second, Extent::ThroughNext, Side::Left);
    let with_second = extruded(&backend, "extrude (through next)", args);
    let grown = with_second - with_first;
    let expected = POST * POST * (OFFSET - THICKNESS);
    assert!((grown - expected).abs() <= VOLUME_TOLERANCE, "grew {grown} mm^3, not {expected}");

    // Close the part without saving; its plane goes with it.
    let close = CloseSpec { document: doc, discard: true };
    let closed = timed("close", || backend.document_close(&close));
    let closed = closed.unwrap_or_else(|refusal| panic!("the close was refused: {refusal}"));
    assert_eq!(closed.document, doc);
    assert!(backend.made_planes().is_empty(), "{:?}", backend.made_planes());
}
