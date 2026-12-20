// SPDX-License-Identifier: MIT OR Apache-2.0
//! The from/to part of `live_holes_real.rs` (issue 108): holes between two planes `se_plane`
//! made, against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it
//! did not create. Each test creates one new part document with the test block (20 mm to the
//! right of plane 1), adds planes parallel to plane 1, places its holes on plane 1 so that each
//! opens on a face of the block and the body stays one shell, and closes the part without
//! saving:
//!
//! - planes 12 mm off plane 1 and on the block's far face at 20 mm, a 6 mm simple hole from
//!   the first to the second, then another from the second to the first: each must remove a
//!   6 mm cylinder 8 mm long (226.19 mm^3), as measured on Solid Edge 2026;
//! - a plane 12 mm off plane 1 and a 5 mm hole with a counterbore 9 mm wide and 3 mm deep from
//!   plane 1 to it: the counterbore on plane 1 and the hole down to 12 mm (367.57 mm^3
//!   measured);
//! - the same two planes as the first test and an M6 hole from the hole database "ANSI Metric"
//!   between them with its thread modelled (`Holes.AddFromToEx`): it must read back as
//!   modelled and remove more than the cosmetic hole between those planes (151.91 mm^3
//!   measured).
//!
//! Each COM call times out after 30 s; on any error the test stops at once without retrying
//! (the part may then stay open; close it without saving). When Solid Edge is not running it
//! says so and passes.

use std::f64::consts::PI;

use solidedge_mcp::backend::{PlaneParent, PlaneSite, PlaneSpec, Thread, ThreadDepth};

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
/// The counterbore hole: the hole's diameter, the counterbore's diameter and its depth
/// (millimetres).
const COUNTERBORED_MM: (f64, f64, f64) = (5.0, 9.0, 3.0);
/// What the counterbore hole from plane 1 to the plane 12 mm off it removed, as measured
/// (cubic millimetres).
const COUNTERBORED_REMOVES_MM3: f64 = 367.57;
/// The hole database and the size of the hole whose thread is modelled.
const METRIC: (&str, &str) = ("ANSI Metric", "M6");
/// What the cosmetic M6 hole between the planes 12 mm and 20 mm off plane 1 removed, as
/// measured (cubic millimetres): a modelled thread removes more.
const COSMETIC_REMOVES_MM3: f64 = 151.91;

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

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with a counterbore hole between \
            planes and closes it without saving"]
fn a_counterbore_hole_between_planes_starts_on_its_plane_and_ends_on_the_to_plane() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    let to = plane_at(&backend, doc, PLANES_AT.0);
    let (hole, wide, deep) = COUNTERBORED_MM;
    let kind = HoleKind::Counterbore { diameter: metres(wide), depth: metres(deep) };
    let extent = HoleExtent::from_to(PlaneParent::Base(1), to).unwrap();
    let shape = HoleShape { diameter: metres(hole), kind, extent };
    // The counterbore on plane 1, then the hole from its bottom down to the plane at 12 mm.
    let head = PI * (wide / 2.0).powi(2) * deep;
    let rest = PI * (hole / 2.0).powi(2) * (PLANES_AT.0 - deep);
    let removes_mm3 = head + rest;
    assert!((removes_mm3 - COUNTERBORED_REMOVES_MM3).abs() <= ROUNDING_MM3, "{removes_mm3}");
    let spec = one_hole(doc, FIRST_AT, &shape);
    let label = "hole (counterbore, from plane 1 to 12 mm)";
    let done = timed(label, || backend.hole(&spec));
    check_hole(label, &done, removes_mm3 * M3_PER_MM3);
    close_discarding(&backend, doc);
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with a modelled thread between \
            planes and closes it without saving"]
fn a_modelled_thread_runs_between_two_planes() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    let near = plane_at(&backend, doc, PLANES_AT.0);
    let far = plane_at(&backend, doc, PLANES_AT.1);
    let (standard, size) = (METRIC.0.to_owned(), METRIC.1.to_owned());
    let depth = ThreadDepth::Full;
    let thread = Thread { standard, size, depth, left_handed: false, physical: true };
    let shape = HoleShape::tapped(thread, HoleExtent::from_to(near, far).unwrap());
    let spec = one_hole(doc, SECOND_AT, &shape);
    let done = timed("hole (physical thread, from 12 mm to 20 mm)", || backend.hole(&spec));
    let thread = done.holes[0].thread.clone().expect("the thread read back");
    println!("  {thread:?}, removed {:?} m^3", done.removed_by(0));
    assert_eq!(thread.description, METRIC.1);
    assert!(thread.physical, "the thread was not modelled: {thread:?}");
    assert_eq!(done.holes[0].status, Some(FeatureStatus::Ok));
    let removed = done.removed_by(0).expect("the volume removed");
    let cosmetic = COSMETIC_REMOVES_MM3 * M3_PER_MM3;
    assert!(removed > cosmetic + HOLE_TOLERANCE_M3, "removed {removed} m^3, cosmetic {cosmetic}");
    close_discarding(&backend, doc);
}
