// SPDX-License-Identifier: MIT OR Apache-2.0
//! A tapered hole (no Solid Edge): its numbers and words, each refusal, what it takes beside
//! its taper, and the calculated volumes against the volumes measured on Solid Edge 2026.

use super::options::{checked, none};
use super::*;
use crate::backend::modeling::hole::taper::{
    TAPER_BY_ANGLE, TAPER_BY_RATIO, TAPER_DIM_AT_BOTTOM, TAPER_DIM_AT_TOP, TREATMENT_TAPERED,
};

/// How far a calculated volume may be from a measured one given to three decimals of a cubic
/// millimetre, in cubic metres.
const MEASURED_TOLERANCE_M3: f64 = 1e-12;
/// Cubic metres per cubic millimetre.
const M3_PER_MM3: f64 = 1e-9;
/// The two ends a tapered hole's diameter can be at.
const TOP: DiameterAt = DiameterAt::Top;
const BOTTOM: DiameterAt = DiameterAt::Bottom;

/// A tapered hole whose wall leans by `by`, its diameter at `diameter_at`.
fn tapered(by: TaperBy, diameter_at: DiameterAt) -> HoleKind {
    HoleKind::Tapered(Taper { by, diameter_at })
}

/// A 6 mm hole 10 mm deep that tapers 5 degrees per side, its diameter at `diameter_at`.
fn usual(diameter_at: DiameterAt) -> HoleShape {
    shape(tapered(TaperBy::Angle(5.0), diameter_at), finite(10.0))
}

/// A hole 10 mm deep with a V bottom of 118 degrees.
fn pointed() -> HoleExtent {
    HoleExtent::Finite { depth: mm(10.0), bottom_angle_deg: Some(118.0) }
}

/// A chamfer of 1 mm at 45 degrees.
fn chamfer() -> Option<Chamfer> {
    Some(Chamfer { setback: mm(1.0), angle_deg: 45.0 })
}

#[test]
fn a_tapered_hole_is_a_regular_hole_with_its_own_numbers_and_words() {
    let kind = tapered(TaperBy::Angle(5.0), BOTTOM);
    assert_eq!((kind.type_number(), kind.label()), (HOLE_TYPE_SIMPLE, "tapered"));
    assert_eq!(TREATMENT_TAPERED, 38);
    assert_eq!((TAPER_BY_ANGLE, TAPER_BY_RATIO), (45, 46));
    assert_eq!((TAPER_DIM_AT_TOP, TAPER_DIM_AT_BOTTOM), (147, 148));
    for (by, method, value, words) in [
        (TaperBy::Angle(5.0), 45, 5.0, "5 degrees per side"),
        (TaperBy::Ratio(0.1), 46, 0.1, "0.1 of radius per unit of depth"),
    ] {
        assert_eq!((by.method(), by.value(), by.words().as_str()), (method, value, words));
    }
    assert_eq!(TaperBy::Ratio(0.1).slope(), 0.1);
    assert!((TaperBy::Angle(45.0).slope() - 1.0).abs() < 1e-12);
    for (at, constant, word, other) in [(TOP, 147, "top", BOTTOM), (BOTTOM, 148, "bottom", TOP)] {
        assert_eq!((at.constant(), at.word(), at.other()), (constant, word, other));
    }
    assert_eq!(DiameterAt::default(), BOTTOM);
}

#[test]
fn a_tapered_hole_removes_what_was_measured() {
    let angle = TaperBy::Angle;
    let ratio = TaperBy::Ratio;
    // 6 mm, 10 mm deep; cubic millimetres.
    for (by, diameter_at, extent, measured) in [
        (angle(5.0), TOP, finite(10.0), 208.303),
        (angle(5.0), BOTTOM, finite(10.0), 373.215),
        (angle(2.0), TOP, finite(10.0), 251.108),
        (angle(10.0), TOP, finite(10.0), 149.118),
        (angle(10.0), BOTTOM, finite(10.0), 481.486),
        (ratio(0.1), TOP, finite(10.0), 198.968),
        (ratio(0.1), BOTTOM, finite(10.0), 387.463),
        (ratio(0.05), BOTTOM, finite(10.0), 332.485),
        // The frustum and the cone of a plain 6 mm hole's V bottom.
        (angle(5.0), BOTTOM, pointed(), 390.204),
    ] {
        let hole = shape(tapered(by, diameter_at), extent);
        let volume = hole.volume().unwrap();
        let expected = measured * M3_PER_MM3;
        assert!((volume - expected).abs() <= MEASURED_TOLERANCE_M3, "{hole:?}: {volume}");
        assert_eq!(none().volume(&hole), Some(volume), "{hole:?}");
        assert!(checked(hole.clone(), none()).is_ok(), "{hole:?}");
    }
}

#[test]
fn the_other_end_follows_the_taper_and_the_wide_end_is_the_widest() {
    // A ratio of 0.1 over 10 mm changes the radius by 1 mm, the diameter by 2 mm.
    for (diameter_at, other, widest) in [(TOP, 4.0, 6.0), (BOTTOM, 8.0, 8.0)] {
        let taper = Taper { by: TaperBy::Ratio(0.1), diameter_at };
        let hole = shape(HoleKind::Tapered(taper), finite(10.0));
        let end = hole.taper_other_end(taper).unwrap();
        assert!((end - mm(other)).abs() < 1e-12, "{diameter_at:?}: {end}");
        assert!((hole.widest() - mm(widest)).abs() < 1e-12, "{diameter_at:?}");
        let through = shape(HoleKind::Tapered(taper), HoleExtent::ThroughAll);
        assert_eq!(through.taper_other_end(taper), None);
        assert_eq!(through.widest(), mm(6.0));
    }
}

#[test]
fn centres_are_kept_apart_by_the_wide_end() {
    // 5 degrees over 10 mm widens a 6 mm hole to about 7.75 mm at the top.
    let centres = || vec![at(0.0, 0.0), at(7.0, 0.0)];
    assert!(spec(centres(), usual(TOP)).checked().is_ok());
    let err = spec(centres(), usual(BOTTOM)).checked().unwrap_err();
    assert!(err.contains("closer than the largest diameter (7.7497"), "{err}");
}

#[test]
fn good_tapers_pass_and_bad_ones_are_refused_with_what_was_given() {
    let angle = |degrees: f64, diameter_at| tapered(TaperBy::Angle(degrees), diameter_at);
    let ratio = |ratio: f64, diameter_at| tapered(TaperBy::Ratio(ratio), diameter_at);
    for good in [
        shape(angle(20.0, BOTTOM), finite(10.0)),
        shape(angle(89.0, BOTTOM), finite(10.0)),
        shape(ratio(0.29, TOP), finite(10.0)),
        shape(angle(5.0, BOTTOM), pointed()),
    ] {
        let result = checked(good.clone(), none());
        assert!(result.is_ok(), "{good:?}: {result:?}");
    }
    let needs_depth = "A tapered hole needs a `depth`: Solid Edge does not make one with \
                       `through_all` or `through_next`";
    for (bad, expected) in [
        (shape(angle(5.0, BOTTOM), HoleExtent::ThroughAll), needs_depth),
        (shape(angle(5.0, TOP), HoleExtent::ThroughNext), needs_depth),
        (shape(angle(0.0, BOTTOM), finite(10.0)), "`taper.angle` is 0 degrees; give the angle"),
        (shape(angle(-5.0, BOTTOM), finite(10.0)), "`taper.angle` is -5 degrees"),
        (shape(angle(90.0, BOTTOM), finite(10.0)), "`taper.angle` is 90 degrees"),
        (shape(angle(f64::NAN, TOP), finite(10.0)), "`taper.angle` is NaN degrees"),
        (shape(ratio(0.0, BOTTOM), finite(10.0)), "`taper.ratio` is 0; give a number above zero"),
        (shape(ratio(-0.1, TOP), finite(10.0)), "`taper.ratio` is -0.1;"),
        (shape(ratio(f64::INFINITY, BOTTOM), finite(10.0)), "`taper.ratio` is inf;"),
        (
            shape(angle(5.0, TOP), pointed()),
            "`bottom_angle` given for a tapered hole with `diameter_at` \"top\", where it was \
             not measured",
        ),
        (
            // Measured: Solid Edge makes a hole that removes nothing, without an error.
            shape(angle(20.0, TOP), finite(10.0)),
            "The taper closes before the hole's `depth` (10 mm): a hole of diameter 6 mm at the \
             top that tapers 20 degrees per side closes at a depth of 8.2424",
        ),
        (
            // The radius of 3 mm is used up at exactly 10 mm.
            shape(ratio(0.3, TOP), finite(10.0)),
            "that tapers 0.3 of radius per unit of depth closes at a depth of 10 mm",
        ),
        (shape(ratio(1e9, BOTTOM), finite(10.0)), "The taper widens the hole to"),
        (shape(angle(5.0, BOTTOM), finite(0.0)), "`depth` is 0 mm"),
    ] {
        let err = checked(bad.clone(), none()).unwrap_err();
        assert!(err.contains(expected), "{bad:?}: {err} / {expected}");
    }
}

#[test]
fn a_tapered_hole_takes_a_depth_tolerance_and_no_other_option() {
    let deviations = Deviations { upper: mm(0.1), lower: mm(-0.05) };
    let toleranced = |tolerances: Tolerances| HoleOptions { tolerances, ..none() };
    let on_depth = toleranced(Tolerances { depth: Some(deviations), ..Tolerances::default() });
    assert!(checked(usual(BOTTOM), on_depth).is_ok());
    let unit = Some(Tolerance::Unit(deviations));
    let on_diameter = toleranced(Tolerances { diameter: unit, ..Tolerances::default() });
    let recess = Tolerances { counterbore_diameter: Some(deviations), ..Tolerances::default() };
    let not_measured = "given for a tapered hole, where it was not measured; leave it out";
    for (hole, options, expected) in [
        (
            usual(BOTTOM),
            HoleOptions { start_chamfer: chamfer(), ..none() },
            format!("`start_chamfer` {not_measured}"),
        ),
        (
            usual(TOP),
            HoleOptions { end_chamfer: chamfer(), ..none() },
            format!("`end_chamfer` {not_measured}"),
        ),
        (
            usual(BOTTOM),
            HoleOptions { neck_chamfer: chamfer(), ..none() },
            format!("`neck_chamfer` {not_measured}"),
        ),
        (
            shape(tapered(TaperBy::Angle(5.0), BOTTOM), pointed()),
            HoleOptions { depth_to: Some(DepthTo::Tip), ..none() },
            "`depth_to` given for a tapered hole, where it was not measured".to_owned(),
        ),
        (
            usual(BOTTOM),
            HoleOptions { depth_to: Some(DepthTo::Flat), ..none() },
            "`depth_to` given for a tapered hole".to_owned(),
        ),
        (
            usual(BOTTOM),
            HoleOptions { cut_diameter: Some(CutDiameter::Nominal), ..none() },
            "`cut_diameter` is for a tapped hole".to_owned(),
        ),
        (
            usual(BOTTOM),
            HoleOptions { thread_clearance: Some(mm(0.1)), ..none() },
            "`thread_clearance` is for a modelled thread".to_owned(),
        ),
        (
            usual(BOTTOM),
            on_diameter,
            "`tolerances.diameter` given for a tapered hole, where it was not measured".to_owned(),
        ),
        (
            usual(TOP),
            toleranced(recess),
            "`tolerances.counterbore_diameter` given for a tapered hole; it is for a \
             counterbore or counterdrill hole"
                .to_owned(),
        ),
    ] {
        let err = checked(hole.clone(), options).unwrap_err();
        assert!(err.contains(&expected), "{hole:?}: {err} / {expected}");
    }
}
