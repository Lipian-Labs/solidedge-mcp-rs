// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tolerances part of `live_holes_real.rs`: tolerances on a hole's sizes against the
//! running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it
//! did not create: its one test creates one new part document with the test block and places
//! three holes in it: a 6 mm hole through the block with two deviations on its diameter, one
//! with the fit class "H7", and a counterbored hole with deviations on its counterbore's
//! diameter and depth. Each must remove what the same hole removes without a tolerance, as
//! measured on Solid Edge 2026, and the fit must read back the limits +0.0127 / 0 mm. Last it
//! asks for the fit class "ZZ9", which Solid Edge does not know, and checks that it is
//! refused; then it closes the part without saving. Each COM call times out after 30 s; on
//! any error the test stops at once without retrying (the part may then stay open; close it
//! without saving). When Solid Edge is not running it says so and passes.

use solidedge_mcp::backend::{ClassName, Deviations, Fit, Tolerance, Tolerances};

use super::options::{M3_PER_MM3, close_discarding, counterbore, headed, new_block, none, simple};
use super::*;

/// What a 6 mm hole through the block's 20 mm removes, with or without a tolerance (cubic
/// millimetres).
const THROUGH_MM3: f64 = 565.487;
/// What a 6 mm hole 15 mm deep with a counterbore 11 mm wide and 5 mm deep removes (cubic
/// millimetres).
const COUNTERBORED_MM3: f64 = 757.909;
/// The limits of the fit class H7 on a 6 mm hole (metres).
const H7_UPPER_M: f64 = 1.27e-5;
const H7_LOWER_M: f64 = 0.0;
/// How far a limit read back may be from the measured one (metres).
const LIMIT_TOLERANCE_M: f64 = 1e-9;

/// Deviations of `upper` and `lower` millimetres.
fn unit(upper: f64, lower: f64) -> Deviations {
    Deviations { upper: metres(upper), lower: metres(lower) }
}

/// A fit of the hole class `name` on the hole's diameter.
fn fit(name: &str) -> Tolerances {
    let hole = ClassName::parse(name, "fit").unwrap();
    let fit = Tolerance::Fit(Fit { hole, shaft: None });
    Tolerances { diameter: Some(fit), ..Tolerances::default() }
}

/// One hole of `shape` at `centre` (millimetres) in `doc`, with `tolerances`.
fn toleranced(
    doc: DocId,
    centre: (f64, f64),
    (shape, tolerances): (&HoleShape, Tolerances),
) -> HoleSpec {
    let mut spec = one_hole(doc, centre, shape);
    spec.options = HoleOptions { tolerances, ..none() };
    spec.checked().unwrap()
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with toleranced holes and closes it \
            without saving"]
fn tolerances_change_no_volume_and_a_fit_reads_its_limits_back() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    let through = simple(HoleExtent::ThroughAll);

    // Two deviations on the diameter: the hole removes what the plain hole removes.
    let diameter = Some(Tolerance::Unit(unit(0.1, -0.05)));
    let deviations = Tolerances { diameter, ..Tolerances::default() };
    let spec = toleranced(doc, (-12.0, -7.0), (&through, deviations));
    let done = timed("hole (diameter deviations)", || backend.hole(&spec));
    check_hole("diameter deviations", &done, THROUGH_MM3 * M3_PER_MM3);
    assert_eq!(done.holes[0].fit, None);

    // A fit class: the same volume, and its limits read back.
    let spec = toleranced(doc, (12.0, -7.0), (&through, fit("H7")));
    let done = timed("hole (fit H7)", || backend.hole(&spec));
    check_hole("fit H7", &done, THROUGH_MM3 * M3_PER_MM3);
    let read = done.holes[0].fit.expect("the limits of H7");
    println!("  H7 limits read back: {read:?}");
    let (upper, lower) = (read.upper.expect("the upper limit"), read.lower.expect("the lower"));
    assert!((upper - H7_UPPER_M).abs() <= LIMIT_TOLERANCE_M, "upper limit {upper} m");
    assert!((lower - H7_LOWER_M).abs() <= LIMIT_TOLERANCE_M, "lower limit {lower} m");

    // Deviations on a counterbore's diameter and depth.
    let recess = Tolerances {
        counterbore_diameter: Some(unit(0.2, 0.0)),
        counterbore_depth: Some(unit(0.1, -0.1)),
        ..Tolerances::default()
    };
    let spec = toleranced(doc, (-10.0, 7.0), (&headed(counterbore()), recess));
    let done = timed("hole (counterbore tolerances)", || backend.hole(&spec));
    check_hole("counterbore tolerances", &done, COUNTERBORED_MM3 * M3_PER_MM3);

    // A fit class Solid Edge does not know: refused, and its hole data deleted again.
    let spec = toleranced(doc, (10.0, 7.0), (&through, fit("ZZ9")));
    let err = backend.hole(&spec).expect_err("the fit class ZZ9");
    println!("hole (fit ZZ9): {err}");
    assert_eq!(err.kind(), ErrorKind::Failed, "{err}");
    assert!(err.to_string().contains("does not know the fit class \"ZZ9\""), "{err}");
    assert!(err.to_string().contains("the unused hole data was deleted again"), "{err}");

    close_discarding(&backend, doc);
}
