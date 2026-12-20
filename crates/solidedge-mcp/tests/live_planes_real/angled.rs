// SPDX-License-Identifier: MIT OR Apache-2.0
//! The angled part of `live_planes_real.rs` (issue 108): a plane at an angle to plane 1, a
//! sketch on it and an extrusion from it, against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_planes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes or saves a document
//! it did not create: its one test creates one new part document and adds a reference plane
//! 30 degrees from plane 1 about its line with plane 2. Measured on Solid Edge 2026, that
//! plane's normal is (0.5, 0, 0.866). It draws a circle of 5 mm radius on the plane, which
//! must read fully defined (located against two fixed construction lines) with its frame:
//! origin (0, 0, 0), x along (0, -1, 0), y along (0.866, 0, -0.5). It extrudes the circle
//! 10 mm, the part's first feature: the body is a cylinder of 785.398 mm^3, whatever the
//! plane's tilt. Then it closes its part without saving. Each COM call times out
//! after 30 s; on any error the test stops at once without retrying, and the part may then
//! stay open: close it without saving. When Solid Edge is not running it says so and passes.

use std::f64::consts::PI;

use super::*;

/// The plane's angle to plane 1 (degrees), on the normal side.
const ANGLE: f64 = 30.0;
/// The normal it reads back: (sin 30, 0, cos 30).
const NORMAL: [f64; 3] = [0.5, 0.0, 0.866_025_403_784_438_6];
/// The difference allowed in each component of the normal.
const NORMAL_TOLERANCE: f64 = 1e-6;
/// The sketch frame measured on that plane: origin (metres), x and y directions, the y
/// direction being (cos 30, 0, -sin 30).
const ORIGIN: [f64; 3] = [0.0, 0.0, 0.0];
const X_DIRECTION: [f64; 3] = [0.0, -1.0, 0.0];
const Y_DIRECTION: [f64; 3] = [0.866_025, 0.0, -0.5];
/// The difference allowed in each component of the frame.
const FRAME_TOLERANCE: f64 = 1e-4;
/// The circle on the plane: its centre and radius (millimetres).
const CENTRE: (f64, f64) = (20.0, 20.0);
const RADIUS: f64 = 5.0;
/// The length of the extrusion (millimetres).
const LENGTH: f64 = 10.0;
/// The difference allowed between the cylinder's measured and calculated volume (cubic
/// millimetres): wider than for flat faces, as a volume read approximately is less exact on
/// a curved one.
const CYLINDER_TOLERANCE: f64 = 0.1;

/// Draw `spec` on the angled plane and give its sketch id: it must read fully defined,
/// located against the construction lines, with the measured frame.
fn located(backend: &ComBackend, spec: &SketchSpec) -> SketchId {
    let done = timed("sketch (circle on the angled plane)", || backend.sketch(spec));
    println!("  frame {:?}, report {:?}", done.frame, done.constraints);
    assert!(done.constraints.construction_axes, "{:?}", done.constraints);
    assert_eq!(done.constraints.under_defined, Some(false), "{:?}", done.constraints);
    assert!(done.constraints.free.is_empty(), "{:?}", done.constraints.free);
    let frame = done.frame.expect("the sketch's frame");
    let pairs = [(frame.origin, ORIGIN), (frame.x, X_DIRECTION), (frame.y, Y_DIRECTION)];
    for (read, expected) in pairs {
        let near = read.iter().zip(expected).all(|(r, e)| (r - e).abs() <= FRAME_TOLERANCE);
        assert!(near, "{frame:?}: {read:?}, expected {expected:?}");
    }
    done.id.unwrap_or_else(|| panic!("Profile.End answered {}", done.status))
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and closes it without saving"]
fn a_plane_at_30_degrees_to_plane_1_about_plane_2_takes_a_sketch_that_extrudes() {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let backend = ComBackend::solid_edge(TIMEOUT);
    let doc = match backend.part_new() {
        Ok(part) => part.id,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };

    // The plane: 30 degrees from plane 1, about its line with plane 2.
    let parent = PlaneSite::of_base(1).expect("base plane 1");
    let pivot = PlaneSite::of_base(2).expect("base plane 2");
    let spec = PlaneSpec::angled(doc, parent, (ANGLE, pivot)).unwrap();
    let made = timed("plane (30 degrees)", || backend.plane(&spec));
    println!(
        "  made as {:?}, status {:?}, global {:?}, normal {:?}, planes {:?} -> {:?}",
        made.made_name, made.status, made.global, made.normal, made.count_before, made.count_after
    );
    assert!(made.reads_good(), "{made:?}");
    let normal = made.normal.expect("the normal");
    for (read, expected) in normal.iter().zip(NORMAL) {
        assert!((read - expected).abs() <= NORMAL_TOLERANCE, "{normal:?}, expected {NORMAL:?}");
    }
    let plane = made.id.expect("the plane's id");
    let known = backend.made_planes();
    assert!(known.iter().any(|p| p.id == plane && p.base.is_none()), "{known:?}");

    // A circle on the plane, extruded 10 mm: the first feature of the part.
    let centre = Point { x: metres(CENTRE.0), y: metres(CENTRE.1) };
    let circle = Element::Circle { centre, radius: metres(RADIUS) };
    let sketch = SketchSpec::on_angled(doc, plane, (vec![circle], None)).unwrap();
    let sketch = located(&backend, &sketch);
    let length = Extent::Finite(metres(LENGTH));
    let volume = extruded(&backend, "extrude (10 mm)", (doc, sketch, length, Side::Right));
    let expected = PI * RADIUS * RADIUS * LENGTH;
    assert!((volume - expected).abs() <= CYLINDER_TOLERANCE, "{volume} mm^3, not {expected}");

    // Close the part without saving; its plane goes with it.
    let close = CloseSpec { document: doc, discard: true };
    let closed = timed("close", || backend.document_close(&close));
    let closed = closed.unwrap_or_else(|refusal| panic!("the close was refused: {refusal}"));
    assert_eq!(closed.document, doc);
    assert!(backend.made_planes().is_empty(), "{:?}", backend.made_planes());
}
