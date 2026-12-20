// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hole tool's checks and text, without Solid Edge.

use std::f64::consts::PI;

use super::*;
use crate::backend::FeatureStatus;
use crate::backend::modeling::hole::{HoleDone, HoleMade, Located};
use crate::backend::modeling::{DocId, VolumeAccuracy};

mod between;
mod next;
mod options;
mod pipe;
mod tapered;
mod tapped;
mod tolerances;

pub(super) fn reg() -> Registered {
    Registered { documents: vec![DocId(1)], ..Registered::default() }
}

fn centre(x: f64, y: f64) -> CentreArg {
    CentreArg { x, y }
}

/// A simple 6 mm hole through all at (10, 5) mm on plane 1 of doc-1.
pub(super) fn args() -> HoleArgs {
    HoleArgs {
        document: "doc-1".into(),
        plane: 1,
        units: UnitsArg::Mm,
        at: vec![centre(10.0, 5.0)],
        kind: None,
        diameter: Some(6.0),
        taper: None,
        diameter_at: None,
        counterbore_diameter: None,
        counterbore_depth: None,
        countersink_diameter: None,
        countersink_angle: None,
        standard: None,
        size: None,
        thread_depth: None,
        left_handed: None,
        physical_thread: None,
        cut_diameter: None,
        thread_clearance: None,
        depth: None,
        through_all: Some(true),
        through_next: None,
        from_plane: None,
        to_plane: None,
        bottom_angle: None,
        depth_to: None,
        start_chamfer: None,
        end_chamfer: None,
        neck_chamfer: None,
        tolerances: None,
        side: None,
        dry_run: None,
    }
}

/// [`args`] with a depth of 10 mm in place of through all.
pub(super) fn blind() -> HoleArgs {
    HoleArgs { depth: Some(10.0), through_all: None, ..args() }
}

fn counterbored() -> HoleArgs {
    HoleArgs {
        kind: Some("counterbore".into()),
        counterbore_diameter: Some(10.0),
        counterbore_depth: Some(3.0),
        ..blind()
    }
}

fn countersunk() -> HoleArgs {
    HoleArgs { kind: Some("countersink".into()), countersink_diameter: Some(12.0), ..args() }
}

pub(super) fn refusal(args: &HoleArgs) -> String {
    prepare_hole(args, &reg()).unwrap_err()
}

fn made(x: Located, y: Located, volume_after: f64) -> HoleMade {
    HoleMade {
        centre: Point { x: 0.01, y: 0.005 },
        name: Some("Hole_1".to_owned()),
        status: Some(FeatureStatus::Ok),
        x,
        y,
        depth: None,
        volume_after: Some(volume_after),
        thread: None,
        fit: None,
    }
}

fn driven(variable: &str, value: f64) -> Located {
    Located::Driven { variable: Some(variable.to_owned()), value: Some(value) }
}

/// One hole that lowered the body's volume from 2e-5 m^3 to `after`.
pub(super) fn done(after: f64) -> HoleDone {
    HoleDone {
        plane_name: Some("Top".to_owned()),
        volume_before: Some(2.0e-5),
        volume_accuracy: VolumeAccuracy::Accurate,
        holes: vec![made(driven("V417", 0.01), driven("V418", 0.005), after)],
        shells: Some(1),
    }
}

#[test]
fn a_simple_through_hole_is_the_default_into_the_right_side() {
    let spec = prepare_hole(&args(), &reg()).unwrap();
    assert_eq!(spec.shape.kind, HoleKind::Simple);
    assert_eq!(spec.shape.extent, HoleExtent::ThroughAll);
    assert_eq!((spec.document, spec.plane, spec.side), (DocId(1), 1, Side::Right));
    assert!((spec.shape.diameter - 0.006).abs() < 1e-12);
    assert!((spec.centres[0].x - 0.01).abs() < 1e-12 && (spec.centres[0].y - 0.005).abs() < 1e-12);
}

#[test]
fn inches_and_the_left_side_are_taken() {
    let inch = HoleArgs { units: UnitsArg::In, side: Some(SideArg::Left), ..blind() };
    let spec = prepare_hole(&inch, &reg()).unwrap();
    assert!((spec.shape.diameter - 6.0 * 0.0254).abs() < 1e-12);
    assert_eq!((spec.side, spec.units), (Side::Left, Units::Inch));
    let HoleExtent::Finite { depth, bottom_angle_deg } = spec.shape.extent else { panic!() };
    assert!((depth - 0.254).abs() < 1e-12);
    assert_eq!(bottom_angle_deg, None);
}

#[test]
fn a_counterbore_takes_its_two_sizes() {
    let spec = prepare_hole(&counterbored(), &reg()).unwrap();
    let HoleKind::Counterbore { diameter, depth } = spec.shape.kind else { panic!() };
    assert!((diameter - 0.01).abs() < 1e-12 && (depth - 0.003).abs() < 1e-12);
}

#[test]
fn a_countersink_defaults_to_82_degrees() {
    let spec = prepare_hole(&countersunk(), &reg()).unwrap();
    let HoleKind::Countersink { diameter, angle_deg } = spec.shape.kind else { panic!() };
    assert!((diameter - 0.012).abs() < 1e-12);
    assert_eq!(angle_deg, 82.0);
    let wide = HoleArgs { countersink_angle: Some(90.0), ..countersunk() };
    let spec = prepare_hole(&wide, &reg()).unwrap();
    let HoleKind::Countersink { angle_deg, .. } = spec.shape.kind else { panic!() };
    assert_eq!(angle_deg, 90.0);
}

#[test]
fn the_kind_is_read_without_regard_to_case_or_spaces() {
    let shouted = HoleArgs { kind: Some(" CounterBore ".into()), ..counterbored() };
    let spec = prepare_hole(&shouted, &reg()).unwrap();
    assert_eq!(spec.shape.kind.label(), "counterbore");
}

#[test]
fn a_bottom_angle_of_zero_is_a_flat_bottom() {
    for (given, expected) in [(None, None), (Some(0.0), None), (Some(118.0), Some(118.0))] {
        let spec = prepare_hole(&HoleArgs { bottom_angle: given, ..blind() }, &reg()).unwrap();
        let HoleExtent::Finite { bottom_angle_deg, .. } = spec.shape.extent else { panic!() };
        assert_eq!(bottom_angle_deg, expected, "{given:?}");
    }
}

#[test]
fn bad_arguments_are_refused_with_what_was_given() {
    let kind = |word: &str| Some(word.to_owned());
    for (bad, expected) in [
        (HoleArgs { document: "doc-9".into(), ..args() }, "No document doc-9 was created"),
        (HoleArgs { at: Vec::new(), ..args() }, "`at` holds 0 centres; give 1 to 16"),
        (HoleArgs { at: vec![centre(0.0, 0.0); 17], ..args() }, "holds 17 centres"),
        (HoleArgs { diameter: Some(0.0), ..args() }, "`diameter` is 0 mm; give a length above"),
        (HoleArgs { diameter: None, ..args() }, "Give the hole's `diameter` (only a tapped hole"),
        (HoleArgs { kind: kind("slot"), ..args() }, "`kind` is \"slot\"; give \"simple\""),
        (HoleArgs { depth: Some(10.0), ..args() }, "Give only one of `depth`, `through_all"),
        (HoleArgs { through_all: None, ..args() }, "Give the hole's depth as `depth`, or"),
        (HoleArgs { through_all: Some(false), ..args() }, "Give the hole's depth as `depth`, or"),
        (HoleArgs { depth: Some(-2.0), ..blind() }, "`depth` is -2 mm"),
        (HoleArgs { bottom_angle: Some(118.0), ..args() }, "`bottom_angle` is for a hole with a"),
        (HoleArgs { bottom_angle: Some(180.0), ..blind() }, "`bottom_angle` is 180 degrees"),
        (HoleArgs { plane: 4, ..args() }, "`plane` is 4; give 1, 2 or 3"),
        (HoleArgs { side: Some(SideArg::Symmetric), ..args() }, "give `side` \"right\" or"),
        (
            HoleArgs { counterbore_depth: Some(3.0), ..args() },
            "`counterbore_depth` given for a simple hole, which does not take it",
        ),
        (
            HoleArgs { countersink_angle: Some(90.0), ..counterbored() },
            "`countersink_angle` given for a counterbore hole",
        ),
        (
            HoleArgs { counterbore_diameter: Some(10.0), ..countersunk() },
            "`counterbore_diameter` given for a countersink hole",
        ),
        (
            HoleArgs { counterbore_depth: None, ..counterbored() },
            "A counterbore needs `counterbore_diameter` and `counterbore_depth`.",
        ),
        (
            HoleArgs { countersink_diameter: None, ..countersunk() },
            "A countersink needs `countersink_diameter`.",
        ),
        (
            HoleArgs { counterbore_diameter: Some(5.0), ..counterbored() },
            "`counterbore_diameter` is 5 mm, not larger than `diameter` (6 mm)",
        ),
        (
            HoleArgs { counterbore_depth: Some(10.0), ..counterbored() },
            "The counterbore is 10 mm deep, not less than the hole's `depth` (10 mm)",
        ),
        (
            HoleArgs { countersink_angle: Some(30.0), ..countersunk() },
            "`countersink_angle` is 30 degrees; give an angle from 60 to 120",
        ),
        (
            HoleArgs { at: vec![centre(0.0, 0.0), centre(4.0, 0.0)], ..args() },
            "Centres 1 and 2 are 4 mm apart, closer than the largest diameter (6 mm)",
        ),
    ] {
        let err = refusal(&bad);
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn a_dry_run_names_the_shape_the_centres_and_the_calculated_volume() {
    let spec = prepare_hole(&counterbored(), &reg()).unwrap();
    let text = hole_dry_run(&spec);
    let expected = "Dry run: doc-1 would get 1 counterbore hole(s) of diameter 6 mm, counterbore \
                    10 mm wide and 3 mm deep, 10 mm deep with a flat bottom on reference plane 1, \
                    into its right side, at (10 mm, 5 mm). Calculated: a hole of this shape \
                    removes 4.335398e-7 m^3";
    assert!(text.starts_with(expected), "{text}");
    assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    let through = hole_dry_run(&prepare_hole(&countersunk(), &reg()).unwrap());
    assert!(through.contains("countersink 12 mm wide at 82 degrees, through all"), "{through}");
    assert!(through.contains("no volume is calculated to compare with"), "{through}");
}

#[test]
fn a_hole_reports_its_name_place_variables_and_volumes() {
    let spec = prepare_hole(&args(), &reg()).unwrap();
    let text = hole_text(&spec, &done(1.9e-5)).unwrap();
    for expected in [
        "Placed 1 simple hole(s) of diameter 6 mm, through all in doc-1 on reference plane 1 \
         (\"Top\"), into its right side.",
        "1. \"Hole_1\" at (10 mm, 5 mm), status OK: x is driven by \"V417\" = 0.010000000 m; y \
         is driven by \"V418\" = 0.005000000 m.",
        "   Volume removed: 1.000000e-6 m^3 (0.061024 in^3).",
        "Body volume before: 2.000000e-5 m^3",
        "Body volume after: 1.900000e-5 m^3",
        "Volume removed in all: 1.000000e-6 m^3",
        "Body shells: 1 (one connected solid).",
        "se_variable_set",
        "Look at the part with se_view.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("approximate"), "{text}");
    let mut coarse = done(1.9e-5);
    coarse.volume_accuracy = VolumeAccuracy::Approximate;
    let text = hole_text(&spec, &coarse).unwrap();
    for expected in [
        "   Volume removed: 1.000000e-6 m^3 (0.061024 in^3) (approximate).",
        "Body volume before: 2.000000e-5 m^3 (1.220475 in^3) (approximate).",
        "Volume removed in all: 1.000000e-6 m^3 (0.061024 in^3) (approximate).",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_coordinate_that_is_not_driven_is_said_with_its_reason() {
    let spec = prepare_hole(&args(), &reg()).unwrap();
    let mut on_axis = done(1.9e-5);
    on_axis.holes[0].x = Located::OnAxis;
    on_axis.holes[0].y = Located::NotDriven("it cannot drive".to_owned());
    let text = hole_text(&spec, &on_axis).unwrap();
    let expected = "x is not driven: the centre lies on the base y axis, where a distance of \
                    zero cannot be dimensioned; y is not driven: it cannot drive.";
    assert!(text.contains(expected), "{text}");
}

#[test]
fn a_finite_hole_that_removes_less_than_calculated_only_partly_met_material() {
    let spec = prepare_hole(&blind(), &reg()).unwrap();
    let calculated = PI * 0.003 * 0.003 * 0.01;
    let mut whole = done(2.0e-5 - calculated);
    whole.holes[0].depth = Some(0.01);
    let text = hole_text(&spec, &whole).unwrap();
    assert!(text.contains("status OK, depth 10 mm:"), "{text}");
    assert!(text.contains("Calculated: a hole of this shape removes 2.827433e-7 m^3"), "{text}");
    assert!(!text.contains("only partly met material"), "{text}");
    let text = hole_text(&spec, &done(2.0e-5 - calculated / 2.0)).unwrap();
    assert!(text.contains("That is less than the calculated volume"), "{text}");
    assert!(text.contains("the hole only partly met material"), "{text}");
}

#[test]
fn a_through_hole_is_not_compared_with_a_calculated_volume() {
    let spec = prepare_hole(&args(), &reg()).unwrap();
    let text = hole_text(&spec, &done(2.0e-5 - 1.0e-12)).unwrap();
    assert!(text.contains("no volume is calculated to compare with"), "{text}");
    assert!(!text.contains("only partly met material"), "{text}");
}

#[test]
fn a_hole_that_is_not_confirmed_is_an_error_that_says_the_holes_stay() {
    let spec = prepare_hole(&args(), &reg()).unwrap();
    let mut warned = done(1.9e-5);
    warned.holes[0].status = Some(FeatureStatus::Warned);
    let mut unread = done(1.9e-5);
    unread.volume_before = None;
    for (bad, expected) in [
        (warned, "status warned"),
        (done(2.0e-5), "Volume removed: none; the body's volume did not go down."),
        (unread, "Volume removed: unknown (a volume could not be read)."),
    ] {
        let err = hole_text(&spec, &bad).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
        assert!(err.contains("The holes listed were added and stay"), "{err}");
        assert!(!err.contains("se_variable_set"), "{err}");
    }
}

#[test]
fn fewer_holes_than_centres_is_an_error() {
    let two = HoleArgs { at: vec![centre(10.0, 5.0), centre(30.0, 5.0)], ..args() };
    let spec = prepare_hole(&two, &reg()).unwrap();
    let err = hole_text(&spec, &done(1.9e-5)).unwrap_err();
    assert!(err.starts_with("Placed 1 simple hole(s)"), "{err}");
    assert!(err.contains("Not every hole is confirmed"), "{err}");
}
