// SPDX-License-Identifier: MIT OR Apache-2.0
//! A counterdrilled hole and a hole's options (no Solid Edge): which hole takes which option,
//! their sizes, and the calculated volumes against the volumes measured on Solid Edge 2026.

use super::*;

/// How far a calculated volume may be from a measured one given to three decimals of a cubic
/// millimetre, in cubic metres.
const MEASURED_TOLERANCE_M3: f64 = 1e-12;

/// Cubic millimetres as cubic metres.
fn mm3(value: f64) -> f64 {
    value * 1e-9
}

pub(super) fn counterdrill(diameter: f64, depth: f64, angle_deg: f64) -> HoleKind {
    HoleKind::Counterdrill { diameter: mm(diameter), depth: mm(depth), angle_deg }
}

/// A hole `depth` mm deep with a V bottom of `angle_deg`.
fn v_bottom(depth: f64, angle_deg: f64) -> HoleExtent {
    HoleExtent::Finite { depth: mm(depth), bottom_angle_deg: Some(angle_deg) }
}

/// A chamfer of 1 mm at `angle_deg`.
fn chamfer(angle_deg: f64) -> Option<Chamfer> {
    Some(Chamfer { setback: mm(1.0), angle_deg })
}

pub(super) fn none() -> HoleOptions {
    HoleOptions::default()
}

/// A tapped hole through all, its thread modelled when `physical`.
pub(super) fn tapped(physical: bool) -> HoleShape {
    HoleShape::tapped(Thread { physical, ..unc(ThreadDepth::Full) }, HoleExtent::ThroughAll)
}

/// One hole of `shape` with `options`, checked.
pub(super) fn checked(shape: HoleShape, options: HoleOptions) -> Result<HoleSpec, String> {
    HoleSpec { options, ..spec(vec![at(0.0, 0.0)], shape) }.checked()
}

#[test]
fn a_counterdrill_has_its_type_number_word_and_widest_diameter() {
    let kind = counterdrill(11.0, 3.0, 118.0);
    assert_eq!((kind.type_number(), kind.label()), (36, "counterdrill"));
    assert_eq!(shape(kind, finite(15.0)).widest(), mm(11.0));
}

#[test]
fn a_counterdrill_removes_what_was_measured() {
    // 6 mm, 11 mm wide and 3 mm deep, a cone of 118 degrees, 15 mm deep: 669.617 mm^3.
    let hole = shape(counterdrill(11.0, 3.0, 118.0), finite(15.0));
    let volume = hole.volume().unwrap();
    assert!((volume - mm3(669.617)).abs() <= MEASURED_TOLERANCE_M3, "{volume}");
    assert_eq!(none().volume(&hole), Some(volume));
}

#[test]
fn good_counterdrills_pass_and_bad_ones_are_refused_with_what_was_given() {
    for good in [
        shape(counterdrill(11.0, 3.0, 118.0), finite(15.0)),
        shape(counterdrill(11.0, 30.0, 90.0), HoleExtent::ThroughAll),
        shape(counterdrill(11.0, 3.0, 179.0), finite(4.0)),
    ] {
        let result = checked(good.clone(), none());
        assert!(result.is_ok(), "{good:?}: {result:?}");
    }
    for (bad, expected) in [
        (
            shape(counterdrill(6.0, 3.0, 118.0), finite(15.0)),
            "`counterbore_diameter` is 6 mm, not larger than `diameter` (6 mm)",
        ),
        (shape(counterdrill(11.0, 0.0, 118.0), finite(15.0)), "`counterbore_depth` is 0 mm"),
        (
            shape(counterdrill(11.0, 3.0, 0.0), finite(15.0)),
            "`countersink_angle` is 0 degrees; for a counterdrill give an angle above 0 and below \
             180",
        ),
        (shape(counterdrill(11.0, 3.0, 180.0), finite(15.0)), "`countersink_angle` is 180"),
        (shape(counterdrill(11.0, 3.0, f64::NAN), finite(15.0)), "`countersink_angle` is NaN"),
        (
            // 90 degrees: the cone is as high as the radii differ, 2.5 mm, below the 3 mm.
            shape(counterdrill(11.0, 3.0, 90.0), finite(5.5)),
            "The counterdrill (its wide part and its cone) is 5.5 mm deep, not less than the \
             hole's `depth` (5.5 mm)",
        ),
    ] {
        let err = checked(bad, none()).unwrap_err();
        assert!(err.contains(expected), "{err} / {expected}");
    }
}

#[test]
fn a_depth_to_the_tip_takes_the_cone_out_of_the_cylinder() {
    // Measured: 6 mm, 10 mm deep, 118 degrees: 299.732 mm^3 to the flat, 248.765 to the tip.
    let hole = shape(HoleKind::Simple, v_bottom(10.0, 118.0));
    let to = |depth_to: DepthTo| HoleOptions { depth_to: Some(depth_to), ..none() };
    for (options, measured) in
        [(none(), 299.732), (to(DepthTo::Flat), 299.732), (to(DepthTo::Tip), 248.765)]
    {
        let volume = options.volume(&hole).unwrap();
        assert!((volume - mm3(measured)).abs() <= MEASURED_TOLERANCE_M3, "{options:?}: {volume}");
    }
    assert_eq!(none().volume(&hole), hole.volume());
    assert_eq!((DepthTo::Flat.constant(), DepthTo::Tip.constant()), (145, 146));
}

#[test]
fn a_hole_without_a_depth_and_a_tapped_hole_have_no_volume_of_their_own() {
    let options = HoleOptions { end_chamfer: chamfer(45.0), ..none() };
    assert_eq!(options.volume(&shape(HoleKind::Simple, HoleExtent::ThroughAll)), None);
    assert_eq!(none().volume(&HoleShape::tapped(unc(ThreadDepth::Full), finite(10.0))), None);
}

#[test]
fn a_tapped_hole_is_cut_at_the_diameter_asked_for() {
    let read = read("1/4-20 UNC", Some(0.00635));
    for (cut, constant, word, diameter) in [
        (CutDiameter::Minor, 1, "minor", read.minor),
        (CutDiameter::TapDrill, 0, "tap drill", read.tap_drill),
        (CutDiameter::Nominal, 2, "nominal", read.nominal),
    ] {
        assert_eq!((cut.constant(), cut.word(), cut.of(&read)), (constant, word, diameter));
        let options = HoleOptions { cut_diameter: Some(cut), ..none() };
        assert_eq!((options.cut(), options.cut_at(&read)), (cut, diameter));
    }
    assert_eq!((none().cut(), none().cut_at(&read)), (CutDiameter::Minor, read.minor));
}

#[test]
fn the_chamfers_are_listed_in_the_order_start_end_neck() {
    assert!(!none().has_chamfer());
    let start = HoleOptions { start_chamfer: chamfer(30.0), ..none() };
    let options = HoleOptions { neck_chamfer: chamfer(60.0), ..start };
    assert!(options.has_chamfer());
    let listed: Vec<(&str, &str, f64)> =
        options.chamfers().map(|(at, c)| (at.argument(), at.word(), c.angle_deg)).collect();
    assert_eq!(listed, [("start_chamfer", "start", 30.0), ("neck_chamfer", "neck", 60.0)]);
}

#[test]
fn good_options_pass() {
    let start = HoleOptions { start_chamfer: chamfer(45.0), ..none() };
    let both = HoleOptions { end_chamfer: chamfer(89.0), ..start };
    let end = HoleOptions { end_chamfer: chamfer(1.0), ..none() };
    let neck = HoleOptions { neck_chamfer: chamfer(45.0), ..start };
    let cut = HoleOptions { cut_diameter: Some(CutDiameter::TapDrill), ..start };
    let clearance = HoleOptions { thread_clearance: Some(mm(0.1)), ..start };
    let to_tip = HoleOptions { depth_to: Some(DepthTo::Tip), ..none() };
    let to_flat = HoleOptions { depth_to: Some(DepthTo::Flat), ..none() };
    let (through, v) = (HoleExtent::ThroughAll, v_bottom(10.0, 118.0));
    for (hole, options) in [
        (shape(HoleKind::Simple, finite(10.0)), start),
        (shape(HoleKind::Simple, through), both),
        (shape(countersink(12.0, 82.0), through), end),
        (shape(counterbore(10.0, 3.0), finite(10.0)), neck),
        (tapped(false), cut),
        (tapped(true), clearance),
        (shape(HoleKind::Simple, v), to_tip),
        (shape(counterbore(10.0, 3.0), v), to_flat),
        (HoleShape::tapped(unc(ThreadDepth::Full), v), to_tip),
    ] {
        let result = checked(hole.clone(), options);
        assert!(result.is_ok(), "{hole:?} {options:?}: {result:?}");
    }
}

#[test]
fn an_option_on_a_hole_that_does_not_take_it_is_refused() {
    let start = HoleOptions { start_chamfer: chamfer(45.0), ..none() };
    let end = HoleOptions { end_chamfer: chamfer(45.0), ..none() };
    let neck = HoleOptions { neck_chamfer: chamfer(45.0), ..none() };
    let to_tip = HoleOptions { depth_to: Some(DepthTo::Tip), ..none() };
    let to_flat = HoleOptions { depth_to: Some(DepthTo::Flat), ..none() };
    let cut = HoleOptions { cut_diameter: Some(CutDiameter::Nominal), ..none() };
    let clearance = HoleOptions { thread_clearance: Some(mm(0.1)), ..none() };
    let through = HoleExtent::ThroughAll;
    for (hole, options, expected) in [
        (
            shape(countersink(12.0, 82.0), through),
            start,
            "`start_chamfer` given for a countersink hole, where it was not measured",
        ),
        (
            shape(counterdrill(11.0, 3.0, 118.0), through),
            start,
            "`start_chamfer` given for a counterdrill hole",
        ),
        (
            shape(HoleKind::Simple, finite(10.0)),
            end,
            "`end_chamfer` is for a hole that goes through the part: Solid Edge ignores it on a \
             hole with a `depth`",
        ),
        (shape(HoleKind::Simple, through), neck, "`neck_chamfer` is for a counterbore hole"),
        (shape(counterdrill(11.0, 3.0, 118.0), through), neck, "`neck_chamfer` is for a"),
        (tapped(false), neck, "`neck_chamfer` is for a counterbore hole"),
        (
            shape(HoleKind::Simple, through),
            to_tip,
            "`depth_to` is for a hole with a `depth` and a `bottom_angle`",
        ),
        (shape(HoleKind::Simple, finite(10.0)), to_flat, "`depth_to` is for a hole with a"),
        (
            // 90 degrees: the cone is as high as the radius, 3 mm.
            shape(HoleKind::Simple, v_bottom(3.0, 90.0)),
            to_tip,
            "`depth_to` is \"tip\", and the V bottom's cone is 3 mm high, not less than the \
             hole's `depth` (3 mm)",
        ),
        (shape(HoleKind::Simple, through), cut, "`cut_diameter` is for a tapped hole"),
        (shape(counterbore(10.0, 3.0), through), cut, "`cut_diameter` is for a tapped hole"),
        (tapped(true), cut, "`cut_diameter` cannot be given with `physical_thread: true`"),
        (
            shape(HoleKind::Simple, through),
            clearance,
            "`thread_clearance` is for a modelled thread: give it with `kind` \"tapped\" and \
             `physical_thread: true`",
        ),
        (tapped(false), clearance, "`thread_clearance` is for a modelled thread"),
    ] {
        let err = checked(hole.clone(), options).unwrap_err();
        assert!(err.contains(expected), "{hole:?}: {err} / {expected}");
    }
    // A depth to the flat needs no room for the cone.
    assert!(checked(shape(HoleKind::Simple, v_bottom(3.0, 90.0)), to_flat).is_ok());
}

#[test]
fn bad_option_sizes_are_refused_with_what_was_given() {
    let chamfered =
        |setback: f64, angle_deg: f64| Some(Chamfer { setback: mm(setback), angle_deg });
    let through = shape(HoleKind::Simple, HoleExtent::ThroughAll);
    let recessed = shape(counterbore(10.0, 3.0), HoleExtent::ThroughAll);
    for (hole, options, expected) in [
        (
            through.clone(),
            HoleOptions { start_chamfer: chamfered(0.0, 45.0), ..none() },
            "`start_chamfer.setback` is 0 mm; give a length above zero",
        ),
        (
            through.clone(),
            HoleOptions { end_chamfer: chamfered(-1.0, 45.0), ..none() },
            "`end_chamfer.setback` is -1 mm",
        ),
        (
            through.clone(),
            HoleOptions { start_chamfer: chamfered(1.0, 0.0), ..none() },
            "`start_chamfer.angle` is 0 degrees; give an angle above 0 and below 90",
        ),
        (
            through,
            HoleOptions { end_chamfer: chamfered(1.0, 90.0), ..none() },
            "`end_chamfer.angle` is 90 degrees",
        ),
        (
            recessed,
            HoleOptions { neck_chamfer: chamfered(1.0, f64::NAN), ..none() },
            "`neck_chamfer.angle` is NaN degrees",
        ),
        (
            tapped(true),
            HoleOptions { thread_clearance: Some(0.0), ..none() },
            "`thread_clearance` is 0 mm; give a length above zero",
        ),
    ] {
        let err = checked(hole.clone(), options).unwrap_err();
        assert!(err.contains(expected), "{hole:?}: {err} / {expected}");
    }
}
