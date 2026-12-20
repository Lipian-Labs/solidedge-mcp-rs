// SPDX-License-Identifier: MIT OR Apache-2.0
//! The from/to part of `live_planes_real.rs` (issue 108): cuts and a protrusion between two
//! planes `se_plane` made, against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_planes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes or saves a document
//! it did not create: its one test creates one new part document and extrudes the 40 x 30 mm
//! block 20 mm to the right of plane 1. It adds two planes inside the block, 5 mm and 15 mm to
//! the right of plane 1, and cuts a 10 x 10 mm square drawn on plane 1 from the first plane to
//! the second (1000 mm^3), then a second square from the second plane to the first (1000 mm^3
//! again): measured on Solid Edge 2026, the order does not matter and the sketch's plane need
//! not be one of the two. Then it adds two planes beyond the block's face, 30 mm and 40 mm to
//! the right of plane 1, and extrudes a third square between them: measured, that adds a
//! separate lump of 1000 mm^3 with no error. Last it closes its part without saving. Each COM
//! call times out after 30 s; on any error the test stops at once without retrying, and the
//! part may then stay open: close it without saving. When Solid Edge is not running it says so
//! and passes.

use solidedge_mcp::backend::modeling::EXTENT_FROM_TO;
use solidedge_mcp::backend::{CutExtrudeSpec, PlaneParent};

use super::*;

/// The offsets from plane 1 of the two planes inside the block (millimetres).
const INSIDE: (f64, f64) = (5.0, 15.0);
/// The offsets from plane 1 of the two planes beyond the block's face (millimetres).
const BEYOND: (f64, f64) = (30.0, 40.0);
/// Where each square starts on plane 1 (millimetres): all over the block, apart.
const CUT_AT: (f64, f64) = (5.0, 5.0);
const REVERSED_AT: (f64, f64) = (25.0, 15.0);
const LUMP_AT: (f64, f64) = (15.0, 5.0);

/// A new part, or nothing when Solid Edge is not running.
fn new_part(backend: &ComBackend) -> Option<DocId> {
    match backend.part_new() {
        Ok(part) => Some(part.id),
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            None
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    }
}

/// A plane of `doc` `offset` millimetres to the right of plane 1, made and registered.
fn plane_at(backend: &ComBackend, doc: DocId, offset: f64) -> PlaneParent {
    let site = PlaneSite::of_base(1).expect("base plane 1");
    let spec = PlaneSpec::new(doc, site, (offset, Units::Millimetre)).unwrap();
    let made = timed(&format!("plane ({offset} mm)"), || backend.plane(&spec));
    assert!(made.reads_good(), "{made:?}");
    PlaneParent::Made(made.id.expect("the plane's id"))
}

/// A square post's sketch on plane 1 of `doc`, starting at `at`.
fn square(backend: &ComBackend, doc: DocId, at: (f64, f64)) -> SketchId {
    let spec = SketchSpec::new(doc, 1, rectangle(at, (POST, POST)), None).unwrap();
    drawn(backend, &format!("sketch (square at {at:?})"), &spec)
}

/// Cut `sketch` of `doc` from one plane to the other: what it removed and the body's volume
/// afterwards, in cubic millimetres.
fn cut_between(
    backend: &ComBackend,
    (doc, sketch): (DocId, SketchId),
    (from, to): (PlaneParent, PlaneParent),
) -> (f64, f64) {
    let extent = Extent::from_to(from, to).unwrap();
    let spec = CutExtrudeSpec::new(doc, sketch, extent, Side::Right).unwrap();
    let done = timed(&format!("cut from {from} to {to}"), || backend.cut_extrude(&spec));
    let status = done.feature.feature.as_ref().and_then(|f| f.status);
    println!(
        "  {}, status {status:?}, ExtentType {:?}, volume {:?} -> {:?} m^3",
        done.feature.method, done.feature.extent_type, done.volume_before, done.feature.volume
    );
    assert_eq!(status, Some(FeatureStatus::Ok));
    assert_eq!(done.feature.extent_type, Some(EXTENT_FROM_TO));
    let removed = done.removed().expect("the volume removed") * MM3_PER_M3;
    (removed, done.feature.volume.expect("the body's volume") * MM3_PER_M3)
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and closes it without saving"]
fn from_to_extrusions_run_between_two_planes_in_either_order() {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_part(&backend) else { return };

    // The block: 40 x 30 mm on plane 1, 20 mm to its right.
    let base = SketchSpec::new(doc, 1, rectangle((0.0, 0.0), BLOCK), None).unwrap();
    let base = drawn(&backend, "sketch (block)", &base);
    let thickness = Extent::Finite(metres(THICKNESS));
    let block = extruded(&backend, "extrude (block)", (doc, base, thickness, Side::Right));
    let expected = BLOCK.0 * BLOCK.1 * THICKNESS;
    assert!((block - expected).abs() <= VOLUME_TOLERANCE, "{block} mm^3, expected {expected}");

    // Two cuts between the planes inside the block, one in each order.
    let (low, high) = (plane_at(&backend, doc, INSIDE.0), plane_at(&backend, doc, INSIDE.1));
    let slab = POST * POST * (INSIDE.1 - INSIDE.0);
    let mut volume = block;
    for (at, planes) in [(CUT_AT, (low, high)), (REVERSED_AT, (high, low))] {
        let (removed, after) = cut_between(&backend, (doc, square(&backend, doc, at)), planes);
        assert!((removed - slab).abs() <= VOLUME_TOLERANCE, "removed {removed} mm^3, not {slab}");
        volume = after;
    }

    // A protrusion between the planes beyond the block's face: a separate lump.
    let (near, far) = (plane_at(&backend, doc, BEYOND.0), plane_at(&backend, doc, BEYOND.1));
    let lump = square(&backend, doc, LUMP_AT);
    let between = Extent::from_to(near, far).unwrap();
    let with_lump = extruded(&backend, "extrude (from/to)", (doc, lump, between, Side::Right));
    let grown = with_lump - volume;
    let expected = POST * POST * (BEYOND.1 - BEYOND.0);
    assert!((grown - expected).abs() <= VOLUME_TOLERANCE, "grew {grown} mm^3, not {expected}");

    // Close the part without saving; its planes go with it.
    let close = CloseSpec { document: doc, discard: true };
    let closed = timed("close", || backend.document_close(&close));
    let closed = closed.unwrap_or_else(|refusal| panic!("the close was refused: {refusal}"));
    assert_eq!(closed.document, doc);
    assert!(backend.made_planes().is_empty(), "{:?}", backend.made_planes());
}
