// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapered form of the hole tool, without Solid Edge: `taper` and `diameter_at` as they
//! arrive, each refusal, and the words of the dry run and of the answer.

use super::options::{counterdrilled, tapped};
use super::*;
use crate::backend::modeling::hole::{DiameterAt, Taper, TaperBy, in_units};

/// A taper of `angle` degrees.
fn by_angle(angle: f64) -> Option<TaperArg> {
    Some(TaperArg { angle: Some(angle), ratio: None })
}

/// A taper of the ratio `ratio`.
fn by_ratio(ratio: f64) -> Option<TaperArg> {
    Some(TaperArg { angle: None, ratio: Some(ratio) })
}

/// A 6 mm hole 10 mm deep that tapers 5 degrees per side, its diameter at the bottom.
fn tapered() -> HoleArgs {
    HoleArgs { kind: Some("tapered".into()), taper: by_angle(5.0), ..blind() }
}

/// [`tapered`] with its diameter at the top.
fn narrowing() -> HoleArgs {
    HoleArgs { diameter_at: Some(DiameterAtArg::Top), ..tapered() }
}

/// [`tapered`] with a V bottom of 118 degrees.
fn pointed() -> HoleArgs {
    HoleArgs { bottom_angle: Some(118.0), ..tapered() }
}

/// A chamfer of 1 mm at the default angle.
fn chamfer() -> Option<ChamferArg> {
    Some(ChamferArg { setback: 1.0, angle: None })
}

#[test]
fn the_taper_arrives_with_the_end_its_diameter_is_at() {
    let (top, bottom) = (Some(DiameterAtArg::Top), Some(DiameterAtArg::Bottom));
    for (taper, diameter_at, expected) in [
        (by_angle(5.0), None, (TaperBy::Angle(5.0), DiameterAt::Bottom)),
        (by_angle(5.0), bottom, (TaperBy::Angle(5.0), DiameterAt::Bottom)),
        (by_angle(2.5), top, (TaperBy::Angle(2.5), DiameterAt::Top)),
        (by_ratio(0.1), None, (TaperBy::Ratio(0.1), DiameterAt::Bottom)),
        (by_ratio(0.05), top, (TaperBy::Ratio(0.05), DiameterAt::Top)),
    ] {
        let asked = HoleArgs { taper, diameter_at, ..tapered() };
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let (by, diameter_at) = expected;
        assert_eq!(spec.shape.kind, HoleKind::Tapered(Taper { by, diameter_at }), "{asked:?}");
        assert!((spec.shape.diameter - 0.006).abs() < 1e-12, "{asked:?}");
    }
}

#[test]
fn a_tapered_hole_takes_a_v_bottom_at_the_bottom_and_a_depth_tolerance() {
    let (upper, lower) = (Some(0.1), Some(-0.05));
    let deviations = ToleranceArg { upper, lower, ..ToleranceArg::default() };
    let on_depth = TolerancesArg { depth: Some(deviations), ..TolerancesArg::default() };
    for good in [pointed(), HoleArgs { tolerances: Some(on_depth), ..tapered() }] {
        let result = prepare_hole(&good, &reg());
        assert!(result.is_ok(), "{good:?}: {result:?}");
    }
}

#[test]
fn a_bad_tapered_hole_is_refused_with_what_to_give() {
    let both = Some(TaperArg { angle: Some(5.0), ratio: Some(0.1) });
    let on_diameter = TolerancesArg {
        diameter: Some(ToleranceArg { fit: Some("H7".into()), ..ToleranceArg::default() }),
        ..TolerancesArg::default()
    };
    let not_measured = "given for a tapered hole, where it was not measured; leave it out";
    let not_taken = "given for a tapered hole, which does not take it";
    for (bad, expected) in [
        (HoleArgs { taper: None, ..tapered() }, "A tapered hole needs `taper`".to_owned()),
        (
            HoleArgs { taper: Some(TaperArg::default()), ..tapered() },
            "`taper` is empty; give `angle`".to_owned(),
        ),
        (
            HoleArgs { taper: both, ..tapered() },
            "`taper` has both `angle` and `ratio`; give only one of them.".to_owned(),
        ),
        (HoleArgs { diameter: None, ..tapered() }, "Give the hole's `diameter`".to_owned()),
        (
            HoleArgs { depth: None, through_all: Some(true), ..tapered() },
            "A tapered hole needs a `depth`".to_owned(),
        ),
        (
            HoleArgs { depth: None, through_next: Some(true), ..tapered() },
            "A tapered hole needs a `depth`".to_owned(),
        ),
        (
            HoleArgs { taper: by_angle(90.0), ..tapered() },
            "`taper.angle` is 90 degrees".to_owned(),
        ),
        (HoleArgs { taper: by_ratio(0.0), ..tapered() }, "`taper.ratio` is 0;".to_owned()),
        (
            HoleArgs { taper: by_angle(20.0), ..narrowing() },
            "The taper closes before the hole's `depth` (10 mm)".to_owned(),
        ),
        (
            HoleArgs { bottom_angle: Some(118.0), ..narrowing() },
            "`bottom_angle` given for a tapered hole with `diameter_at` \"top\"".to_owned(),
        ),
        (
            HoleArgs { depth_to: Some(DepthToArg::Tip), ..pointed() },
            "`depth_to` given for a tapered hole".to_owned(),
        ),
        (
            HoleArgs { start_chamfer: chamfer(), ..tapered() },
            format!("`start_chamfer` {not_measured}"),
        ),
        (HoleArgs { end_chamfer: chamfer(), ..tapered() }, format!("`end_chamfer` {not_measured}")),
        (
            HoleArgs { neck_chamfer: chamfer(), ..tapered() },
            format!("`neck_chamfer` {not_measured}"),
        ),
        (
            HoleArgs { cut_diameter: Some(CutDiameterArg::Nominal), ..tapered() },
            "`cut_diameter` is for a tapped hole".to_owned(),
        ),
        (
            HoleArgs { thread_clearance: Some(0.1), ..tapered() },
            "`thread_clearance` is for a modelled thread".to_owned(),
        ),
        (
            HoleArgs { physical_thread: Some(true), ..tapered() },
            format!("`physical_thread` {not_taken}"),
        ),
        (
            HoleArgs { standard: Some("Test Inch".into()), size: Some("M6".into()), ..tapered() },
            format!("`standard`, `size` {not_taken}"),
        ),
        (
            HoleArgs { counterbore_diameter: Some(10.0), ..tapered() },
            format!("`counterbore_diameter` {not_taken}"),
        ),
        (
            HoleArgs { countersink_angle: Some(90.0), ..tapered() },
            format!("`countersink_angle` {not_taken}"),
        ),
        (
            HoleArgs { tolerances: Some(on_diameter), ..tapered() },
            "`tolerances.diameter` given for a tapered hole".to_owned(),
        ),
    ] {
        let err = refusal(&bad);
        assert!(err.contains(&expected), "{bad:?}: {err} / {expected}");
    }
}

#[test]
fn every_other_kind_refuses_the_arguments_of_a_taper() {
    let top = Some(DiameterAtArg::Top);
    for (kind, plain) in [
        ("simple", args()),
        ("counterbore", counterbored()),
        ("countersink", countersunk()),
        ("counterdrill", counterdrilled()),
        ("tapped", tapped()),
    ] {
        for (bad, given) in [
            (HoleArgs { taper: by_angle(5.0), ..plain.clone() }, "`taper`"),
            (HoleArgs { diameter_at: top, ..plain.clone() }, "`diameter_at`"),
            (
                HoleArgs { taper: by_ratio(0.1), diameter_at: top, ..plain.clone() },
                "`taper`, `diameter_at`",
            ),
        ] {
            let expected = format!("{given} given for a {kind} hole, which does not take it");
            let err = refusal(&bad);
            assert!(err.contains(&expected), "{err} / {expected}");
        }
    }
}

#[test]
fn the_dry_run_and_the_answer_name_the_taper_and_the_other_end() {
    for (asked, shape_words, removes) in [
        (
            tapered(),
            "1 tapered hole(s) of diameter 6 mm at the bottom, tapering 5 degrees per side, \
             10 mm deep with a flat bottom (7.749773 mm at the top)",
            "Calculated: a hole of this shape removes 3.7321",
        ),
        (
            narrowing(),
            "1 tapered hole(s) of diameter 6 mm at the top, tapering 5 degrees per side, 10 mm \
             deep with a flat bottom (4.250227 mm at the bottom)",
            "Calculated: a hole of this shape removes 2.0830",
        ),
        (
            HoleArgs { taper: by_ratio(0.1), ..narrowing() },
            "1 tapered hole(s) of diameter 6 mm at the top, tapering 0.1 of radius per unit of \
             depth, 10 mm deep with a flat bottom (4 mm at the bottom)",
            "Calculated: a hole of this shape removes 1.9896",
        ),
        (
            pointed(),
            "1 tapered hole(s) of diameter 6 mm at the bottom, tapering 5 degrees per side, \
             10 mm deep to a V bottom of 118 degrees (7.749773 mm at the top)",
            "Calculated: a hole of this shape removes 3.9020",
        ),
    ] {
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let dry = hole_dry_run(&spec);
        let start = format!("Dry run: doc-1 would get {shape_words} on reference plane 1, into");
        assert!(dry.starts_with(&start), "{dry}");
        assert!(dry.contains(removes), "{dry}");
        let volume = spec.shape.volume().unwrap();
        let text = hole_text(&spec, &done(2.0e-5 - volume)).unwrap();
        let start = format!("Placed {shape_words} in doc-1 on reference plane 1 (\"Top\")");
        assert!(text.starts_with(&start), "{text}");
        assert!(text.contains(removes), "{text}");
        assert!(!text.contains("only partly met material"), "{text}");
        let half = hole_text(&spec, &done(2.0e-5 - volume / 2.0)).unwrap();
        assert!(half.contains("the hole only partly met material"), "{half}");
    }
}

#[test]
fn the_other_end_is_given_in_the_callers_unit() {
    let (diameter, depth) = (Some(0.25), Some(1.0));
    let inch = HoleArgs { units: UnitsArg::In, diameter, depth, ..tapered() };
    let spec = prepare_hole(&inch, &reg()).unwrap();
    let HoleKind::Tapered(taper) = spec.shape.kind else { panic!("{spec:?}") };
    let other = spec.shape.taper_other_end(taper).unwrap();
    let other = in_units(other, spec.units);
    let words = format!("1 in deep with a flat bottom ({other} at the top)");
    assert!(hole_dry_run(&spec).contains(&words), "{}", hole_dry_run(&spec));
    assert!(words.ends_with(" in at the top)"), "{words}");
}
