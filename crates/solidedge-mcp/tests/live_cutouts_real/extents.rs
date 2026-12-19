// SPDX-License-Identifier: MIT OR Apache-2.0
//! The through-next and through-all part of `live_cutouts_real.rs` (issue 108), against the
//! running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_cutouts_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: its one test creates one new part document and builds in it a
//! block of 200 x 60 x 20 mm, drawn centred on plane 1 and extruded to its right, with a window
//! of 10 x 40 mm cut through it 20 to 30 mm along the length. Base plane 2 lies across the
//! block's length through its middle, and the first coordinate of a sketch on it runs along
//! the block's width (measured on Solid Edge 2026). Two squares of 8 x 8 mm on plane 2, centred
//! on the block's bottom face so half of each is in material (32 mm^2), are cut from it to one
//! side:
//!
//! - through next: 640 mm^3 towards the window (it stops there, 20 mm on), or 3200 mm^3 away
//!   from it (100 mm, to the block's end);
//! - through all, from a square 10 mm further along the width: 2880 mm^3 towards the window
//!   (20 mm and the 70 mm beyond it), or 3200 mm^3 away from it.
//!
//! Which `side` faces the window is not known in the tool's terms, so the first cut tells and
//! the second must agree with it.
//!
//! Not covered here: a feature with nothing ahead of it, which Solid Edge makes with a failed
//! status and the backend deletes again. The scripted double has that path
//! (`src/backend/com/modeling/tests/extent.rs`), and the other test of `live_cutouts_real.rs`
//! meets it once, with a through-all cut away from its block. No through-next or through-all
//! protrusion is made here either: what one adds from these planes was not measured (the
//! measured case stood on a plane 30 mm off a block face, which the tools cannot make yet).
//!
//! It leaves that one new, unsaved part open in Solid Edge; close it without saving. Each COM
//! call times out after 30 s; on any error the test stops at once without retrying. When Solid
//! Edge is not running it says so and passes.

use solidedge_mcp::backend::Extent;
use solidedge_mcp::backend::modeling::{EXTENT_THROUGH_ALL, EXTENT_THROUGH_NEXT};

use super::*;

/// The block: half its length and width, and its height (millimetres).
const HALF_LENGTH: f64 = 100.0;
const HALF_WIDTH: f64 = 30.0;
const THICKNESS: f64 = 20.0;
/// The window: where it starts and ends along the length, and half its width (millimetres).
const WINDOW_NEAR: f64 = 20.0;
const WINDOW_FAR: f64 = 30.0;
const WINDOW_HALF_WIDTH: f64 = 20.0;
/// Half the side of a square (millimetres).
const HALF_SQUARE: f64 = 4.0;
/// How far along the width the second square on plane 2 lies from the first (millimetres).
const SECOND_SQUARE: f64 = 10.0;
/// The part of a square on plane 2 that lies in the block: its upper half (square millimetres).
const IN_MATERIAL: f64 = 2.0 * HALF_SQUARE * HALF_SQUARE;
/// What a cut removes up to the window, to the block's end, and through the window to the
/// block's other end (cubic millimetres).
const TO_WINDOW: f64 = IN_MATERIAL * WINDOW_NEAR;
const TO_END: f64 = IN_MATERIAL * HALF_LENGTH;
const PAST_WINDOW: f64 = IN_MATERIAL * (WINDOW_NEAR + HALF_LENGTH - WINDOW_FAR);
/// The difference allowed between a measured and a calculated removal (cubic millimetres).
const TOLERANCE_MM3: f64 = 0.01;
/// The side the cuts from plane 2 go to.
const SIDE: Side = Side::Right;
/// The sketches made: the block, the window and the two squares on plane 2.
const GOOD_SKETCHES: usize = 4;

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

/// The block on plane 1, extruded to its right, and the window cut through it.
fn block_with_window(backend: &ComBackend, doc: DocId) {
    let outline = rectangle(-HALF_LENGTH, -HALF_WIDTH, HALF_LENGTH, HALF_WIDTH);
    let block = sketch(backend, "sketch (block)", &SketchSpec::new(doc, 1, outline, None).unwrap());
    let extent = Extent::Finite(metres(THICKNESS));
    let spec = ExtrudeSpec { document: doc, sketch: block, extent, side: Side::Right };
    let done = timed("extrude (block)", || backend.extrude(&spec));
    let volume = done.volume.expect("the block's volume");
    let expected = cubic_metres(4.0 * HALF_LENGTH * HALF_WIDTH * THICKNESS);
    assert!((volume - expected).abs() <= expected * VOLUME_TOLERANCE, "{volume} m^3");
    assert_eq!(done.extent_type, None, "a finite extrusion's extent type is not read");

    let outline = rectangle(WINDOW_NEAR, -WINDOW_HALF_WIDTH, WINDOW_FAR, WINDOW_HALF_WIDTH);
    let spec = SketchSpec::new(doc, 1, outline, None).unwrap();
    let window = sketch(backend, "sketch (window)", &spec);
    let spec = through_all(doc, window, Side::Right);
    let done = timed("cut through all (window)", || backend.cut_extrude(&spec));
    let opening = (WINDOW_FAR - WINDOW_NEAR) * 2.0 * WINDOW_HALF_WIDTH * THICKNESS;
    check_cut("window", &done, opening);
    assert_eq!(done.feature.extent_type, Some(EXTENT_THROUGH_ALL), "window");
}

/// A square on `plane` of `doc`, centred `along` millimetres from the origin on the plane's
/// first coordinate.
fn square(backend: &ComBackend, (doc, plane): (DocId, u8), along: f64) -> SketchId {
    let outline = rectangle(along - HALF_SQUARE, -HALF_SQUARE, along + HALF_SQUARE, HALF_SQUARE);
    let spec = SketchSpec::new(doc, plane, outline, None).unwrap();
    sketch(backend, &format!("sketch (square on plane {plane}, {along} mm along)"), &spec)
}

/// What an OK cut of `extent_type` removed, in cubic millimetres.
fn removed_mm3(label: &str, done: &CutDone, extent_type: i64) -> f64 {
    let status = done.feature.feature.as_ref().and_then(|f| f.status);
    println!(
        "  {}, status {status:?}, ExtentType {:?}, volume {:?} -> {:?} m^3",
        done.feature.method, done.feature.extent_type, done.volume_before, done.feature.volume
    );
    assert_eq!(status, Some(FeatureStatus::Ok), "{label}");
    assert_eq!(done.feature.extent_type, Some(extent_type), "{label}");
    let removed = done.removed().unwrap_or_else(|| panic!("{label}: a volume was not read"));
    removed / cubic_metres(1.0)
}

/// Whether two volumes in cubic millimetres agree within [`TOLERANCE_MM3`].
fn agree(measured: f64, calculated: f64) -> bool {
    (measured - calculated).abs() <= TOLERANCE_MM3
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn cuts_through_next_and_through_all_end_where_measured() {
    let _turn = one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_part(&backend) else { return };
    block_with_window(&backend, doc);

    // Through next: up to the window, or to the block's end on the side without one.
    let first = square(&backend, (doc, 2), 0.0);
    let spec = CutExtrudeSpec::new(doc, first, Extent::ThroughNext, SIDE).unwrap();
    let done = timed("cut through next", || backend.cut_extrude(&spec));
    let next = removed_mm3("through next", &done, EXTENT_THROUGH_NEXT);
    let towards_window = agree(next, TO_WINDOW);
    assert!(towards_window || agree(next, TO_END), "through next removed {next} mm^3");

    // Through all, to the same side: past the window when that side has it.
    let second = square(&backend, (doc, 2), SECOND_SQUARE);
    let spec = through_all(doc, second, SIDE);
    let done = timed("cut through all", || backend.cut_extrude(&spec));
    let all = removed_mm3("through all", &done, EXTENT_THROUGH_ALL);
    let expected = if towards_window { PAST_WINDOW } else { TO_END };
    assert!(agree(all, expected), "through all removed {all} mm^3, expected {expected} mm^3");

    // Kept by the registry: the document and the four profiles.
    assert_eq!(backend.live_handles().unwrap(), Some(GOOD_SKETCHES.saturating_add(1)));
}
