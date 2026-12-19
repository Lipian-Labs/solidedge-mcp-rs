// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapered part of `live_holes_real.rs`: tapered holes against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it
//! did not create: its one test creates one new part document with the test block and places
//! nine 6 mm tapered holes 10 mm deep in it, by angle and by ratio, with the diameter at the
//! top and at the bottom, the last with a V bottom; each must remove the volume measured on
//! Solid Edge 2026 for that case. Then it closes the part without saving. Each COM call times
//! out after 30 s; on any error the test stops at once without retrying (the part may then
//! stay open; close it without saving). When Solid Edge is not running it says so and passes.
//!
//! The centres are three columns and three rows in the block of 40 x 30 mm. The widest hole
//! (10 degrees at the bottom, about 9.53 mm wide at the top) is in the middle row between two
//! holes that are 6 mm wide at the top, so at least 1.6 mm of material stays between any two
//! holes and between a hole and the block's sides. No centre is at the origin.

use solidedge_mcp::backend::{DiameterAt, Taper, TaperBy};

use super::options::{M3_PER_MM3, close_discarding, new_block};
use super::*;

/// The diameter and the depth of every case (millimetres).
const DIAMETER_MM: f64 = 6.0;
const DEPTH_MM: f64 = 10.0;
/// The x of the three columns and the y of the three rows (millimetres).
const COLUMNS: [f64; 3] = [-13.0, 1.0, 14.0];
const ROWS: [f64; 3] = [-9.5, 0.0, 9.5];
/// The two ends a tapered hole's diameter can be at.
const TOP: DiameterAt = DiameterAt::Top;
const BOTTOM: DiameterAt = DiameterAt::Bottom;

/// One hole to place: what the case shows, its column and row, its taper, the full angle of a
/// V bottom when it has one, and the volume it removes as measured (cubic millimetres).
type Case = (&'static str, (usize, usize), Taper, Option<f64>, f64);

/// The nine measured cases, each at its own centre.
fn cases() -> [Case; 9] {
    let angle = |degrees: f64, diameter_at| Taper { by: TaperBy::Angle(degrees), diameter_at };
    let ratio = |ratio: f64, diameter_at| Taper { by: TaperBy::Ratio(ratio), diameter_at };
    [
        ("5 degrees, at the top", (0, 0), angle(5.0, TOP), None, 208.303),
        ("10 degrees, at the bottom", (0, 1), angle(10.0, BOTTOM), None, 481.486),
        ("2 degrees, at the top", (0, 2), angle(2.0, TOP), None, 251.108),
        ("10 degrees, at the top", (1, 0), angle(10.0, TOP), None, 149.118),
        ("ratio 0.1, at the bottom", (1, 1), ratio(0.1, BOTTOM), None, 387.463),
        ("ratio 0.1, at the top", (1, 2), ratio(0.1, TOP), None, 198.968),
        ("5 degrees, at the bottom", (2, 0), angle(5.0, BOTTOM), None, 373.215),
        ("ratio 0.05, at the bottom", (2, 1), ratio(0.05, BOTTOM), None, 332.485),
        ("5 degrees, at the bottom, V bottom", (2, 2), angle(5.0, BOTTOM), Some(118.0), 390.204),
    ]
}

/// A tapered hole of [`DIAMETER_MM`] that is [`DEPTH_MM`] deep, with a V bottom of
/// `bottom_angle_deg` when given.
fn tapered(taper: Taper, bottom_angle_deg: Option<f64>) -> HoleShape {
    let extent = HoleExtent::Finite { depth: metres(DEPTH_MM), bottom_angle_deg };
    HoleShape { diameter: metres(DIAMETER_MM), kind: HoleKind::Tapered(taper), extent }
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with tapered holes and closes it \
            without saving"]
fn tapered_holes_remove_what_was_measured() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    for (label, (column, row), taper, bottom_angle_deg, removes) in cases() {
        let shape = tapered(taper, bottom_angle_deg);
        let spec = one_hole(doc, (COLUMNS[column], ROWS[row]), &shape);
        let done = timed(label, || backend.hole(&spec));
        check_hole(label, &done, removes * M3_PER_MM3);
        let calculated = shape.volume().expect("a tapered hole's calculated volume");
        assert!((calculated - removes * M3_PER_MM3).abs() <= HOLE_TOLERANCE_M3, "{label}");
    }
    close_discarding(&backend, doc);
}
