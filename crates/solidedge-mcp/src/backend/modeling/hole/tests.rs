// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hole data's checks, a tapped hole's thread, and the calculated volumes (no Solid Edge).
//! Sizes, standards and thread sizes are invented.

use std::f64::consts::PI;

use super::*;
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::VolumeAccuracy;

mod options;
mod pipe;
mod taper;
mod tolerance;

/// Millimetres as metres.
fn mm(value: f64) -> f64 {
    value * Units::Millimetre.metres()
}

fn at(x: f64, y: f64) -> Point {
    Point { x: mm(x), y: mm(y) }
}

fn finite(depth: f64) -> HoleExtent {
    HoleExtent::Finite { depth: mm(depth), bottom_angle_deg: None }
}

fn shape(kind: HoleKind, extent: HoleExtent) -> HoleShape {
    HoleShape { diameter: mm(6.0), kind, extent }
}

fn counterbore(diameter: f64, depth: f64) -> HoleKind {
    HoleKind::Counterbore { diameter: mm(diameter), depth: mm(depth) }
}

fn countersink(diameter: f64, angle_deg: f64) -> HoleKind {
    HoleKind::Countersink { diameter: mm(diameter), angle_deg }
}

/// A right-hand 1/4-20 UNC thread from the invented hole database "Test Inch".
fn unc(depth: ThreadDepth) -> Thread {
    let (standard, size) = ("Test Inch".to_owned(), "1/4-20 UNC".to_owned());
    Thread { standard, size, depth, left_handed: false, physical: false }
}

fn spec(centres: Vec<Point>, shape: HoleShape) -> HoleSpec {
    HoleSpec {
        document: DocId(1),
        plane: 1,
        side: Side::Right,
        centres,
        shape,
        options: HoleOptions::default(),
        units: Units::Millimetre,
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-18
}

#[test]
fn kinds_have_their_type_numbers_and_words() {
    let tapped = HoleKind::Tapped(unc(ThreadDepth::Full));
    let kinds = [HoleKind::Simple, counterbore(10.0, 3.0), countersink(12.0, 82.0), tapped];
    let numbers: Vec<i64> = kinds.iter().map(HoleKind::type_number).collect();
    assert_eq!(numbers, [33, 34, 35, 33]);
    let words: Vec<&str> = kinds.iter().map(HoleKind::label).collect();
    assert_eq!(words, ["simple", "counterbore", "countersink", "tapped"]);
}

#[test]
fn lengths_are_shown_in_the_callers_unit_without_noise() {
    assert_eq!(in_units(0.00635, Units::Millimetre), "6.35 mm");
    assert_eq!(in_units(0.0254, Units::Inch), "1 in");
    assert_eq!(in_units(0.0, Units::Inch), "0 in");
}

#[test]
fn a_simple_hole_removes_a_cylinder() {
    let hole = shape(HoleKind::Simple, finite(10.0));
    let expected = PI * mm(3.0).powi(2) * mm(10.0);
    assert!(close(hole.volume().unwrap(), expected));
}

#[test]
fn a_counterbore_adds_a_ring_inside_the_depth() {
    let hole = shape(counterbore(10.0, 3.0), finite(10.0));
    let ring = PI * (mm(5.0).powi(2) - mm(3.0).powi(2)) * mm(3.0);
    let expected = PI * mm(3.0).powi(2) * mm(10.0) + ring;
    assert!(close(hole.volume().unwrap(), expected));
}

#[test]
fn a_countersink_adds_a_frustum_less_the_cylinder_it_shares() {
    // 90 degrees: the cone is as deep as the radii differ, 3 mm here.
    let hole = shape(countersink(12.0, 90.0), finite(10.0));
    let (wide, r, height) = (mm(6.0), mm(3.0), mm(3.0));
    let frustum = PI * height * (wide * wide + wide * r + r * r) / 3.0;
    let expected = PI * r * r * mm(10.0) + frustum - PI * r * r * height;
    assert!(close(hole.volume().unwrap(), expected));
}

#[test]
fn a_v_bottom_adds_a_cone_below_the_depth() {
    let extent = HoleExtent::Finite { depth: mm(10.0), bottom_angle_deg: Some(90.0) };
    let hole = shape(HoleKind::Simple, extent);
    // 90 degrees: the cone is as high as the hole's radius.
    let cone = PI * mm(3.0).powi(3) / 3.0;
    assert!(close(hole.volume().unwrap(), PI * mm(3.0).powi(2) * mm(10.0) + cone));
}

#[test]
fn a_through_hole_has_no_volume_of_its_own_but_one_over_a_length() {
    for extent in [HoleExtent::ThroughAll, HoleExtent::ThroughNext] {
        let hole = shape(counterbore(10.0, 3.0), extent);
        assert_eq!(hole.volume(), None, "{extent:?}");
        let same_depth = shape(counterbore(10.0, 3.0), finite(20.0));
        assert!(close(hole.volume_over(mm(20.0)), same_depth.volume().unwrap()), "{extent:?}");
    }
}

#[test]
fn a_removal_falls_short_only_beyond_the_tolerance() {
    let calculated = 2.0e-7;
    assert!(!falls_short(calculated, calculated));
    assert!(!falls_short(calculated * 1.5, calculated));
    assert!(!falls_short(calculated * (1.0 - HOLE_VOLUME_TOLERANCE / 2.0), calculated));
    assert!(falls_short(calculated * (1.0 - HOLE_VOLUME_TOLERANCE * 2.0), calculated));
    assert!(falls_short(0.0, calculated));
}

#[test]
fn good_holes_of_every_kind_pass() {
    let v_bottom = HoleExtent::Finite { depth: mm(10.0), bottom_angle_deg: Some(118.0) };
    for good in [
        shape(HoleKind::Simple, HoleExtent::ThroughAll),
        shape(HoleKind::Simple, HoleExtent::ThroughNext),
        shape(counterbore(10.0, 30.0), HoleExtent::ThroughNext),
        shape(HoleKind::Simple, v_bottom),
        shape(counterbore(10.0, 3.0), finite(10.0)),
        shape(counterbore(10.0, 30.0), HoleExtent::ThroughAll),
        shape(countersink(12.0, 82.0), finite(10.0)),
        shape(countersink(12.0, 60.0), HoleExtent::ThroughAll),
        shape(countersink(12.0, 120.0), HoleExtent::ThroughAll),
    ] {
        let checked = spec(vec![at(0.0, 0.0), at(12.0, 0.0)], good.clone()).checked();
        assert!(checked.is_ok(), "{good:?}: {checked:?}");
    }
}

#[test]
fn bad_sizes_are_refused_with_what_was_given() {
    let v = |angle: f64| HoleExtent::Finite { depth: mm(10.0), bottom_angle_deg: Some(angle) };
    let mut no_diameter = shape(HoleKind::Simple, finite(10.0));
    no_diameter.diameter = 0.0;
    let mut endless = shape(HoleKind::Simple, finite(10.0));
    endless.diameter = f64::INFINITY;
    for (bad, expected) in [
        (no_diameter, "`diameter` is 0 mm; give a length above zero"),
        (endless, "`diameter` is inf mm"),
        (shape(HoleKind::Simple, finite(-1.0)), "`depth` is -1 mm"),
        (shape(HoleKind::Simple, v(0.0)), "`bottom_angle` is 0 degrees"),
        (shape(HoleKind::Simple, v(180.0)), "above 0 and below 180"),
        (
            shape(counterbore(6.0, 3.0), finite(10.0)),
            "`counterbore_diameter` is 6 mm, not larger than `diameter` (6 mm)",
        ),
        (shape(counterbore(10.0, 0.0), finite(10.0)), "`counterbore_depth` is 0 mm"),
        (
            shape(counterbore(10.0, 10.0), finite(10.0)),
            "The counterbore is 10 mm deep, not less than the hole's `depth` (10 mm)",
        ),
        (
            shape(countersink(5.0, 82.0), finite(10.0)),
            "`countersink_diameter` is 5 mm, not larger than `diameter` (6 mm)",
        ),
        (shape(countersink(12.0, 59.0), finite(10.0)), "give an angle from 60 to 120"),
        (shape(countersink(12.0, 121.0), finite(10.0)), "`countersink_angle` is 121 degrees"),
        (shape(countersink(12.0, f64::NAN), finite(10.0)), "`countersink_angle` is NaN"),
        (
            shape(countersink(12.0, 90.0), finite(3.0)),
            "The countersink's cone is 3 mm deep, not less than the hole's `depth` (3 mm)",
        ),
    ] {
        let err = spec(vec![at(0.0, 0.0)], bad).checked().unwrap_err();
        assert!(err.contains(expected), "{err} / {expected}");
    }
}

#[test]
fn the_plane_and_the_side_are_checked() {
    let simple = shape(HoleKind::Simple, HoleExtent::ThroughAll);
    for plane in [0, 4] {
        let mut bad = spec(vec![at(0.0, 0.0)], simple.clone());
        bad.plane = plane;
        assert!(bad.checked().unwrap_err().contains("give 1, 2 or 3"), "{plane}");
    }
    let mut both = spec(vec![at(0.0, 0.0)], simple.clone());
    both.side = Side::Symmetric;
    assert!(both.checked().unwrap_err().contains("give `side` \"right\" or \"left\""));
    let mut left = spec(vec![at(0.0, 0.0)], simple);
    left.side = Side::Left;
    assert_eq!(left.checked().unwrap().side, Side::Left);
}

#[test]
fn the_number_of_centres_is_capped() {
    let simple = shape(HoleKind::Simple, HoleExtent::ThroughAll);
    let row = |count: usize| -> Vec<Point> {
        (0..count).map(|i| at(10.0 * f64::from(u8::try_from(i).unwrap()), 0.0)).collect()
    };
    assert!(spec(row(MAX_HOLES), simple.clone()).checked().is_ok());
    let none = spec(Vec::new(), simple.clone()).checked().unwrap_err();
    assert!(none.contains("`at` holds 0 centres; give 1 to 16"), "{none}");
    let many = spec(row(MAX_HOLES.saturating_add(1)), simple).checked().unwrap_err();
    assert!(many.contains("`at` holds 17 centres"), "{many}");
}

#[test]
fn a_centre_must_be_a_finite_point_in_range() {
    let simple = shape(HoleKind::Simple, HoleExtent::ThroughAll);
    let nan = Point { x: f64::NAN, y: 0.0 };
    let err = spec(vec![at(0.0, 0.0), nan], simple.clone()).checked().unwrap_err();
    assert!(err.contains("centre 2 is NaN"), "{err}");
    let far = Point { x: 0.0, y: 1000.0 };
    assert!(spec(vec![far], simple).checked().unwrap_err().contains("centre 1 is 1000"));
}

#[test]
fn centres_closer_than_the_largest_diameter_are_refused() {
    let wide = shape(counterbore(10.0, 3.0), HoleExtent::ThroughAll);
    let three = vec![at(0.0, 0.0), at(20.0, 0.0), at(20.0, 9.0)];
    let err = spec(three, wide.clone()).checked().unwrap_err();
    assert!(err.contains("Centres 2 and 3 are 9 mm apart"), "{err}");
    assert!(err.contains("the largest diameter (10 mm)"), "{err}");
    // Touching is allowed, and a simple hole only needs its own diameter.
    assert!(spec(vec![at(0.0, 0.0), at(10.0, 0.0)], wide).checked().is_ok());
    let simple = shape(HoleKind::Simple, HoleExtent::ThroughAll);
    assert!(spec(vec![at(0.0, 0.0), at(0.0, 6.5)], simple).checked().is_ok());
}

fn made(volume_after: Option<f64>) -> HoleMade {
    HoleMade {
        centre: at(0.0, 0.0),
        name: Some("Hole_1".to_owned()),
        status: Some(FeatureStatus::Ok),
        x: Located::OnAxis,
        y: Located::OnAxis,
        depth: None,
        volume_after,
        thread: None,
        fit: None,
    }
}

#[test]
fn the_volume_removed_is_known_per_hole_and_in_all() {
    let done = HoleDone {
        plane_name: None,
        volume_before: Some(10.0e-6),
        volume_accuracy: VolumeAccuracy::Accurate,
        holes: vec![made(Some(9.0e-6)), made(Some(7.5e-6))],
        shells: Some(1),
    };
    assert_eq!(done.volume(), Some(7.5e-6));
    assert!(close(done.removed().unwrap(), 2.5e-6));
    assert!(close(done.removed_by(0).unwrap(), 1.0e-6));
    assert!(close(done.removed_by(1).unwrap(), 1.5e-6));
    assert_eq!(done.removed_by(2), None);
}

#[test]
fn a_volume_that_was_not_read_leaves_the_removal_unknown() {
    let done = HoleDone {
        plane_name: None,
        volume_before: None,
        volume_accuracy: VolumeAccuracy::Accurate,
        holes: vec![made(Some(9.0e-6)), made(None), made(Some(7.0e-6))],
        shells: None,
    };
    assert_eq!(done.removed(), None);
    assert_eq!(done.removed_by(0), None);
    assert_eq!(done.removed_by(1), None);
    assert_eq!(done.removed_by(2), None);
}

#[test]
fn a_tapped_hole_takes_no_diameter_and_is_calculated_at_the_minor_diameter() {
    let hole = HoleShape::tapped(unc(ThreadDepth::Full), finite(10.0));
    assert_eq!((hole.diameter, hole.widest(), hole.volume()), (0.0, 0.0, None));
    let cut = hole.cut_at(mm(5.0));
    assert_eq!((cut.kind.clone(), cut.extent), (HoleKind::Simple, finite(10.0)));
    assert!(close(cut.volume().unwrap(), PI * mm(2.5).powi(2) * mm(10.0)));
}

#[test]
fn tapped_centres_are_spaced_by_the_nominal_diameter_once_it_is_known() {
    let hole = HoleShape::tapped(unc(ThreadDepth::Full), HoleExtent::ThroughAll);
    let near = spec(vec![at(0.0, 0.0), at(5.0, 0.0)], hole).checked().unwrap();
    let err = near.check_spacing(mm(6.35)).unwrap_err();
    assert!(err.contains("Centres 1 and 2 are 5 mm apart"), "{err}");
    assert!(err.contains("the largest diameter (6.35 mm)"), "{err}");
    assert!(near.check_spacing(mm(5.0)).is_ok());
}

#[test]
fn the_thread_depth_method_follows_the_thread_and_the_hole() {
    let short = ThreadDepth::Finite(mm(5.0));
    for (depth, extent, method) in [
        (ThreadDepth::Full, finite(10.0), 44),
        (ThreadDepth::Full, HoleExtent::ThroughAll, 16),
        (ThreadDepth::Full, HoleExtent::ThroughNext, 16),
        (short, finite(10.0), 13),
        (short, HoleExtent::ThroughAll, 13),
        (short, HoleExtent::ThroughNext, 13),
    ] {
        assert_eq!(unc(depth).depth_method(extent), method, "{depth:?} {extent:?}");
    }
}

#[test]
fn a_thread_reads_its_hand_and_depth_in_words() {
    let mut left = unc(ThreadDepth::Finite(mm(8.0)));
    left.left_handed = true;
    assert_eq!((left.hand(), left.depth_words(Units::Millimetre)), ("left", "8 mm".to_owned()));
    let full = unc(ThreadDepth::Full);
    let words = (full.hand(), full.depth_words(Units::Inch));
    assert_eq!(words, ("right", "the full depth of the hole".to_owned()));
}

#[test]
fn only_a_tapped_hole_asked_to_be_physical_models_its_thread() {
    let physical = Thread { physical: true, ..unc(ThreadDepth::Full) };
    for (hole, models, noun) in [
        (HoleShape::tapped(physical.clone(), finite(10.0)), true, "modelled thread"),
        (HoleShape::tapped(physical, HoleExtent::ThroughAll), true, "modelled thread"),
        (HoleShape::tapped(unc(ThreadDepth::Full), finite(10.0)), false, "thread"),
    ] {
        assert_eq!(hole.models_thread(), models, "{hole:?}");
        let HoleKind::Tapped(thread) = &hole.kind else { panic!("{hole:?}") };
        assert_eq!(thread.noun(), noun, "{hole:?}");
    }
    for other in [HoleKind::Simple, counterbore(10.0, 3.0), countersink(12.0, 82.0)] {
        assert!(!shape(other, finite(10.0)).models_thread());
    }
}

#[test]
fn a_physical_thread_is_checked_as_a_cosmetic_one() {
    let deep = ThreadDepth::Finite(mm(8.0));
    let good = Thread { physical: true, ..unc(deep) };
    assert!(spec(vec![at(0.0, 0.0)], HoleShape::tapped(good, finite(10.0))).checked().is_ok());
    let too_deep = Thread { physical: true, ..unc(ThreadDepth::Finite(mm(12.0))) };
    let err =
        spec(vec![at(0.0, 0.0)], HoleShape::tapped(too_deep, finite(10.0))).checked().unwrap_err();
    assert!(err.contains("`thread_depth` is 12 mm, deeper than the hole's `depth`"), "{err}");
}

#[test]
fn good_threads_pass() {
    let deep = ThreadDepth::Finite(mm(10.0));
    for (depth, extent) in
        [(ThreadDepth::Full, finite(10.0)), (deep, finite(10.0)), (deep, HoleExtent::ThroughAll)]
    {
        let checked = spec(vec![at(0.0, 0.0)], HoleShape::tapped(unc(depth), extent)).checked();
        assert!(checked.is_ok(), "{depth:?} {extent:?}: {checked:?}");
    }
}

#[test]
fn bad_threads_are_refused_with_what_was_given() {
    let with = |standard: &str, size: &str, depth: ThreadDepth| Thread {
        standard: standard.to_owned(),
        size: size.to_owned(),
        ..unc(depth)
    };
    let full = ThreadDepth::Full;
    let long = "x".repeat(thread::MAX_THREAD_TEXT.saturating_add(1));
    let metric = |depth: ThreadDepth| with("Test Metric", "M6", depth);
    for (bad, extent, expected) in [
        (with(" ", "M6", full), finite(10.0), "`standard` is empty"),
        (with("Test Metric", "", full), finite(10.0), "`size` is empty"),
        (with(&long, "M6", full), finite(10.0), "`standard` is 65 characters long; give at most"),
        (with("Test Metric", "M6\u{7}", full), finite(10.0), "`size` holds a control character"),
        (metric(ThreadDepth::Finite(0.0)), finite(10.0), "`thread_depth` is 0 mm"),
        (
            metric(ThreadDepth::Finite(mm(12.0))),
            finite(10.0),
            "`thread_depth` is 12 mm, deeper than the hole's `depth` (10 mm)",
        ),
        (metric(full), finite(-1.0), "`depth` is -1 mm"),
    ] {
        let err = spec(vec![at(0.0, 0.0)], HoleShape::tapped(bad, extent)).checked().unwrap_err();
        assert!(err.contains(expected), "{err} / {expected}");
    }
}

/// What a tapped hole's data reads back for `description`, with a nominal diameter.
fn read(description: &str, nominal: Option<f64>) -> ThreadRead {
    let description = description.to_owned();
    let (tap_drill, minor) = (Some(0.005_105_4), Some(0.004_975_9));
    let (physical, family, pipe) = (false, None, None);
    ThreadRead { description, nominal, tap_drill, minor, physical, family, pipe }
}

#[test]
fn the_thread_read_back_must_be_the_size_asked_for() {
    let asked = unc(ThreadDepth::Full);
    assert_eq!(read("1/4-20 UNC", Some(0.00635)).check(&asked), Ok(0.00635));
    assert_eq!(read(" 1/4-20 UNC ", Some(0.00635)).check(&asked), Ok(0.00635));
    for (description, nominal, expected) in [
        ("", Some(0.0), "the standard \"Test Inch\" is not one of the hole databases installed"),
        (
            "#1-64 UNC",
            Some(0.00185),
            "Solid Edge does not offer the size \"1/4-20 UNC\" in the standard \"Test Inch\" (it \
             fell back to \"#1-64 UNC\")",
        ),
        ("1/4-20 unc", Some(0.00635), "does not offer the size"),
        ("1/4-20 UNC", None, "read back no nominal diameter"),
        ("1/4-20 UNC", Some(0.0), "read back no nominal diameter"),
    ] {
        let err = read(description, nominal).check(&asked).unwrap_err();
        assert!(err.contains(expected), "{description}: {err}");
    }
}
