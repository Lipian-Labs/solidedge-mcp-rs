// SPDX-License-Identifier: MIT OR Apache-2.0
//! The through-next form of the hole tool, without Solid Edge: exactly one of `depth`,
//! `through_all` and `through_next` is taken, a V bottom is refused with it, and the dry run
//! and the answer name the extent and say that no volume is calculated.

use super::{args, done, refusal, reg};
use crate::backend::modeling::hole::HoleExtent;
use crate::live::holes::{HoleArgs, hole_dry_run, hole_text, prepare_hole};

/// The refusal of more than one extent.
const SEVERAL: &str = "Give only one of `depth`, `through_all: true`, `through_next: true` and \
    `from_plane` with `to_plane`.";
/// The refusal of no extent.
const NONE: &str = "Give the hole's depth as `depth`, or `through_all: true`, or \
    `through_next: true`, or `from_plane` with `to_plane`.";
/// What the texts of a through-next hole say in place of a calculated volume.
const NO_CALCULATED: &str = "A through-next hole is as long as the way to the next face of the \
    body, so no volume is calculated to compare with.";

/// The simple hole of [`args`] to the next face in place of through all.
fn next() -> HoleArgs {
    HoleArgs { through_all: None, through_next: Some(true), ..args() }
}

/// The kind of an extent in one word.
fn word(extent: HoleExtent) -> &'static str {
    match extent {
        HoleExtent::Finite { .. } => "finite",
        HoleExtent::ThroughAll => "all",
        HoleExtent::ThroughNext => "next",
        HoleExtent::FromTo { .. } => "between",
    }
}

#[test]
fn exactly_one_of_the_three_extents_is_taken() {
    let (yes, no, deep) = (Some(true), Some(false), Some(10.0));
    for (depth, through_all, through_next, expected) in [
        (deep, None, None, Ok("finite")),
        (deep, no, no, Ok("finite")),
        (None, yes, None, Ok("all")),
        (None, yes, no, Ok("all")),
        (None, None, yes, Ok("next")),
        (None, no, yes, Ok("next")),
        (deep, yes, None, Err(SEVERAL)),
        (deep, None, yes, Err(SEVERAL)),
        (None, yes, yes, Err(SEVERAL)),
        (deep, yes, yes, Err(SEVERAL)),
        (None, None, None, Err(NONE)),
        (None, no, no, Err(NONE)),
    ] {
        let asked = HoleArgs { depth, through_all, through_next, ..args() };
        let got = prepare_hole(&asked, &reg()).map(|spec| word(spec.shape.extent));
        match (got, expected) {
            (Ok(got), Ok(extent)) => assert_eq!(got, extent, "{asked:?}"),
            (Err(got), Err(said)) => assert!(got.contains(said), "{said}: {got}"),
            (got, _) => panic!("{asked:?}: {got:?}"),
        }
    }
}

#[test]
fn a_v_bottom_is_refused_as_with_through_all() {
    let err = refusal(&HoleArgs { bottom_angle: Some(118.0), ..next() });
    let said = "`bottom_angle` is for a hole with a `depth`; a through-all or through-next hole \
                has no bottom,";
    assert!(err.contains(said), "{err}");
    // A bottom angle of zero is a flat bottom, as when it is left out.
    let flat = HoleArgs { bottom_angle: Some(0.0), ..next() };
    assert_eq!(prepare_hole(&flat, &reg()).unwrap().shape.extent, HoleExtent::ThroughNext);
}

#[test]
fn the_dry_run_and_the_answer_name_the_extent_and_calculate_no_volume() {
    let modelled = HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some("Test Metric".into()),
        size: Some("M6".into()),
        physical_thread: Some(true),
        ..next()
    };
    for (asked, shape) in [
        (next(), "1 simple hole(s) of diameter 6 mm, through to the next face"),
        (modelled, "modelled thread to the full depth of the hole, through to the next face"),
    ] {
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let dry = hole_dry_run(&spec);
        assert!(dry.starts_with("Dry run: doc-1 would get 1 "), "{dry}");
        let text = hole_text(&spec, &done(1.9e-5)).unwrap();
        assert!(text.starts_with("Placed 1 "), "{text}");
        for said in [dry, text] {
            assert!(said.contains(shape), "{shape}: {said}");
            assert!(said.contains(NO_CALCULATED), "{said}");
            assert!(!said.contains("only partly met material"), "{said}");
        }
    }
}
