// SPDX-License-Identifier: MIT OR Apache-2.0
//! The from/to part of `live_holes_real.rs` (issue 108): holes between two planes `se_plane`
//! made, against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it
//! did not create: its one test creates one new part document with the test block (20 mm to
//! the right of plane 1), adds two planes, 12 mm to the right of plane 1 and on the block's far
//! face at 20 mm (so each hole opens on that face and the body stays one shell), and places a 6 mm simple hole on plane 1 from the first plane to the second, then another
//! from the second to the first. Each must remove a 6 mm cylinder 8 mm long (226.19 mm^3), as
//! measured on Solid Edge 2026 between plane 1 and a plane 8 mm off it. Then it closes the
//! part without saving. Each COM call times out after 30 s; on any error the test stops at once
//! without retrying (the part may then stay open; close it without saving). When Solid Edge is
//! not running it says so and passes.

use solidedge_mcp::backend::{PlaneParent, PlaneSite, PlaneSpec};

use super::options::{M3_PER_MM3, close_discarding, new_block};
use super::*;

/// The offsets from plane 1 of the two planes: inside the block and on its far face
/// (millimetres).
const PLANES_AT: (f64, f64) = (12.0, 20.0);
/// The hole's diameter (millimetres).
const DIAMETER_MM: f64 = 6.0;
/// What each hole removes: a 6 mm cylinder 8 mm long (cubic millimetres).
const REMOVES_MM3: f64 = 226.19;
/// The difference allowed between [`REMOVES_MM3`], rounded, and the calculated cylinder.
const ROUNDING_MM3: f64 = 0.01;
/// The centres of the two holes on plane 1 (millimetres), apart and off both axes.
const FIRST_AT: (f64, f64) = (-10.0, -5.0);
const SECOND_AT: (f64, f64) = (10.0, 5.0);

/// A plane of `doc` `offset` millimetres to the right of plane 1, made and registered.
fn plane_at(backend: &ComBackend, doc: DocId, offset: f64) -> PlaneParent {
    let site = PlaneSite::of_base(1).expect("base plane 1");
    let spec = PlaneSpec::new(doc, site, (offset, Units::Millimetre)).unwrap();
    let made = timed(&format!("plane ({offset} mm)"), || backend.plane(&spec));
    assert!(made.reads_good(), "{made:?}");
    PlaneParent::Made(made.id.expect("the plane's id"))
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with two holes between planes and \
            closes it without saving"]
fn a_hole_runs_between_two_planes_in_either_order() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    let near = plane_at(&backend, doc, PLANES_AT.0);
    let far = plane_at(&backend, doc, PLANES_AT.1);
    let length = metres(PLANES_AT.1 - PLANES_AT.0);
    for (label, centre, (from, to)) in [
        ("hole (from 12 mm to 20 mm)", FIRST_AT, (near, far)),
        ("hole (from 20 mm to 12 mm)", SECOND_AT, (far, near)),
    ] {
        let extent = HoleExtent::from_to(from, to).unwrap();
        let shape = HoleShape { diameter: metres(DIAMETER_MM), kind: HoleKind::Simple, extent };
        let calculated = shape.volume_over(length);
        assert!((calculated / M3_PER_MM3 - REMOVES_MM3).abs() <= ROUNDING_MM3, "{calculated}");
        let spec = one_hole(doc, centre, &shape);
        let done = timed(label, || backend.hole(&spec));
        check_hole(label, &done, calculated);
        assert_eq!(done.holes[0].depth, None, "{label}");
    }
    close_discarding(&backend, doc);
}
