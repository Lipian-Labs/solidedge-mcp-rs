// SPDX-License-Identifier: MIT OR Apache-2.0
//! A counterdrill and the options of the hole tool, without Solid Edge: the arguments in
//! metres and degrees, each refusal, the dry run, and the answer with the diameter a tapped
//! hole is cut at, a modelled thread's clearance and what a chamfer means for the calculated
//! volume. The standard is invented.

use std::f64::consts::PI;

use super::*;
use crate::backend::modeling::hole::{Chamfer, CutDiameter, DepthTo, HoleOptions, ThreadRead};

/// What the hole database gives for 1/4-20 UNC (metres).
const NOMINAL: f64 = 0.00635;
const TAP_DRILL: f64 = 0.005_105_4;
const MINOR: f64 = 0.004_975_9;
/// What a 6 mm hole 10 mm deep removes from solid material (cubic metres).
const CYLINDER: f64 = PI * 0.003 * 0.003 * 0.01;
/// What a chamfer says about the calculated volume.
const CHAMFER_MORE: &str =
    "A chamfer removes more than that, so only a removal below it is reported.";

/// A chamfer of `setback` mm at the default angle, or at `angle` degrees.
fn chamfer(setback: f64, angle: Option<f64>) -> Option<ChamferArg> {
    Some(ChamferArg { setback, angle })
}

/// A 6 mm counterdrilled hole 15 mm deep, 11 mm wide for 3 mm.
pub(super) fn counterdrilled() -> HoleArgs {
    HoleArgs {
        kind: Some("counterdrill".into()),
        counterbore_diameter: Some(11.0),
        counterbore_depth: Some(3.0),
        depth: Some(15.0),
        ..blind()
    }
}

/// A 6 mm hole 10 mm deep with a V bottom of 118 degrees.
fn pointed() -> HoleArgs {
    HoleArgs { bottom_angle: Some(118.0), ..blind() }
}

/// A tapped 1/4-20 UNC hole 10 mm deep.
pub(super) fn tapped() -> HoleArgs {
    HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some("Test Inch".into()),
        size: Some("1/4-20 UNC".into()),
        ..blind()
    }
}

/// [`tapped`] with its thread modelled.
fn modelled() -> HoleArgs {
    HoleArgs { physical_thread: Some(true), ..tapped() }
}

/// What the hole data of 1/4-20 UNC reads back, modelled when `physical`.
fn thread_read(physical: bool) -> ThreadRead {
    let description = "1/4-20 UNC".to_owned();
    let (nominal, tap_drill, minor) = (Some(NOMINAL), Some(TAP_DRILL), Some(MINOR));
    let (family, pipe) = (None, None);
    ThreadRead { description, nominal, tap_drill, minor, physical, family, pipe }
}

/// One hole that removed `removed` cubic metres, its thread read back as `thread`.
pub(super) fn removing(removed: f64, thread: Option<ThreadRead>) -> HoleDone {
    let mut placed = done(2.0e-5 - removed);
    placed.holes[0].thread = thread;
    placed
}

#[test]
fn a_counterdrill_takes_a_counterbores_sizes_and_a_cone_angle_of_118_degrees() {
    for (angle, expected) in [(None, 118.0), (Some(90.0), 90.0)] {
        let asked = HoleArgs { countersink_angle: angle, ..counterdrilled() };
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let HoleKind::Counterdrill { diameter, depth, angle_deg } = spec.shape.kind else {
            panic!("{spec:?}")
        };
        assert!((diameter - 0.011).abs() < 1e-12 && (depth - 0.003).abs() < 1e-12);
        assert_eq!(angle_deg, expected, "{angle:?}");
        assert_eq!(spec.options, HoleOptions::default());
    }
}

#[test]
fn the_options_arrive_in_metres_and_degrees() {
    let none = HoleOptions::default();
    let start = Some(Chamfer { setback: 0.001, angle_deg: 45.0 });
    let other = Some(Chamfer { setback: 0.0005, angle_deg: 30.0 });
    let half = chamfer(0.5, Some(30.0));
    for (asked, expected) in [
        (
            HoleArgs { start_chamfer: chamfer(1.0, None), end_chamfer: half, ..args() },
            HoleOptions { start_chamfer: start, end_chamfer: other, ..none },
        ),
        (
            HoleArgs { neck_chamfer: half, ..counterbored() },
            HoleOptions { neck_chamfer: other, ..none },
        ),
        (
            HoleArgs { depth_to: Some(DepthToArg::Tip), ..pointed() },
            HoleOptions { depth_to: Some(DepthTo::Tip), ..none },
        ),
        (
            HoleArgs { depth_to: Some(DepthToArg::Flat), ..pointed() },
            HoleOptions { depth_to: Some(DepthTo::Flat), ..none },
        ),
        (
            HoleArgs { cut_diameter: Some(CutDiameterArg::TapDrill), ..tapped() },
            HoleOptions { cut_diameter: Some(CutDiameter::TapDrill), ..none },
        ),
        (
            HoleArgs { cut_diameter: Some(CutDiameterArg::Nominal), ..tapped() },
            HoleOptions { cut_diameter: Some(CutDiameter::Nominal), ..none },
        ),
        (
            HoleArgs { cut_diameter: Some(CutDiameterArg::Minor), ..tapped() },
            HoleOptions { cut_diameter: Some(CutDiameter::Minor), ..none },
        ),
        (
            HoleArgs { thread_clearance: Some(0.1), ..modelled() },
            HoleOptions { thread_clearance: Some(0.1 * Units::Millimetre.metres()), ..none },
        ),
        (args(), none),
    ] {
        let spec = prepare_hole(&asked, &reg()).unwrap();
        assert_eq!(spec.options, expected, "{asked:?}");
    }
}

#[test]
fn the_option_words_are_read_as_the_schema_names_them() {
    let read = |json: &str| serde_json::from_str::<CutDiameterArg>(json).ok();
    assert_eq!(read("\"tap_drill\""), Some(CutDiameterArg::TapDrill));
    assert_eq!(read("\"minor\""), Some(CutDiameterArg::Minor));
    assert_eq!(read("\"nominal\""), Some(CutDiameterArg::Nominal));
    assert_eq!(read("\"major\""), None);
    let read = |json: &str| serde_json::from_str::<DepthToArg>(json).ok();
    assert_eq!(read("\"flat\""), Some(DepthToArg::Flat));
    assert_eq!(read("\"tip\""), Some(DepthToArg::Tip));
    assert_eq!(read("\"point\""), None);
    let chamfer: ChamferArg = serde_json::from_str("{\"setback\": 1}").unwrap();
    assert_eq!(chamfer, ChamferArg { setback: 1.0, angle: None });
}

#[test]
fn bad_counterdrills_and_options_are_refused_with_what_was_given() {
    let one = chamfer(1.0, None);
    let tip = Some(DepthToArg::Tip);
    let cut = Some(CutDiameterArg::Nominal);
    for (bad, expected) in [
        (
            HoleArgs { counterbore_depth: None, ..counterdrilled() },
            "A counterdrill needs `counterbore_diameter` and `counterbore_depth`",
        ),
        (
            HoleArgs { countersink_diameter: Some(12.0), ..counterdrilled() },
            "`countersink_diameter` given for a counterdrill hole, which does not take it",
        ),
        (
            HoleArgs { size: Some("M6".into()), ..counterdrilled() },
            "`size` given for a counterdrill hole",
        ),
        (
            HoleArgs { countersink_angle: Some(180.0), ..counterdrilled() },
            "`countersink_angle` is 180 degrees; for a counterdrill give an angle above 0",
        ),
        (
            HoleArgs { counterbore_depth: Some(14.0), ..counterdrilled() },
            "The counterdrill (its wide part and its cone) is 15.50215",
        ),
        (
            HoleArgs { kind: Some("counterdril".into()), ..counterdrilled() },
            "`kind` is \"counterdril\"; give \"simple\", \"counterbore\", \"countersink\", \
             \"counterdrill\", \"tapped\" or \"tapered\".",
        ),
        (
            HoleArgs { start_chamfer: one, ..countersunk() },
            "`start_chamfer` given for a countersink hole, where it was not measured",
        ),
        (
            HoleArgs { start_chamfer: one, ..counterdrilled() },
            "`start_chamfer` given for a counterdrill hole",
        ),
        (
            HoleArgs { end_chamfer: one, ..blind() },
            "`end_chamfer` is for a hole that goes through the part",
        ),
        (HoleArgs { neck_chamfer: one, ..args() }, "`neck_chamfer` is for a counterbore hole"),
        (
            HoleArgs { start_chamfer: chamfer(0.0, None), ..args() },
            "`start_chamfer.setback` is 0 mm; give a length above zero",
        ),
        (
            HoleArgs { end_chamfer: chamfer(1.0, Some(90.0)), ..args() },
            "`end_chamfer.angle` is 90 degrees; give an angle above 0 and below 90",
        ),
        (
            HoleArgs { depth_to: tip, ..args() },
            "`depth_to` is for a hole with a `depth` and a `bottom_angle`",
        ),
        (HoleArgs { depth_to: tip, ..blind() }, "`depth_to` is for a hole with a `depth` and a"),
        (
            HoleArgs { depth_to: tip, depth: Some(1.0), ..pointed() },
            "`depth_to` is \"tip\", and the V bottom's cone is 1.802582 mm high, not less than \
             the hole's `depth` (1 mm)",
        ),
        (HoleArgs { cut_diameter: cut, ..args() }, "`cut_diameter` is for a tapped hole"),
        (
            HoleArgs { cut_diameter: cut, ..modelled() },
            "`cut_diameter` cannot be given with `physical_thread: true`",
        ),
        (
            HoleArgs { thread_clearance: Some(0.1), ..tapped() },
            "`thread_clearance` is for a modelled thread: give it with `kind` \"tapped\" and",
        ),
        (
            HoleArgs { thread_clearance: Some(0.1), physical_thread: Some(false), ..tapped() },
            "`thread_clearance` is for a modelled thread",
        ),
        (
            HoleArgs { thread_clearance: Some(0.1), ..args() },
            "`thread_clearance` is for a modelled thread",
        ),
        (
            HoleArgs { thread_clearance: Some(0.0), ..modelled() },
            "`thread_clearance` is 0 mm; give a length above zero",
        ),
    ] {
        let err = refusal(&bad);
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn a_dry_run_names_the_counterdrill_the_options_and_the_calculated_volume() {
    let half = chamfer(0.5, Some(30.0));
    let to = |depth_to: DepthToArg| HoleArgs { depth_to: Some(depth_to), ..pointed() };
    for (asked, said) in [
        (
            HoleArgs { start_chamfer: chamfer(1.0, None), end_chamfer: half, ..args() },
            vec![
                "Dry run: doc-1 would get 1 simple hole(s) of diameter 6 mm, through all, start \
                 chamfer 1 mm at 45 degrees, end chamfer 0.5 mm at 30 degrees on reference plane \
                 1, into its right side, at (10 mm, 5 mm).",
                "no volume is calculated to compare with",
            ],
        ),
        (
            counterdrilled(),
            vec![
                "1 counterdrill hole(s) of diameter 6 mm, counterdrill 11 mm wide and 3 mm deep \
                 with a cone of 118 degrees, 15 mm deep with a flat bottom on reference plane 1",
                "Calculated: a hole of this shape removes 6.696167e-7 m^3",
            ],
        ),
        (
            HoleArgs { neck_chamfer: half, start_chamfer: half, ..counterbored() },
            vec![
                "10 mm deep with a flat bottom, start chamfer 0.5 mm at 30 degrees, neck chamfer \
                 0.5 mm at 30 degrees on reference plane 1",
                "Calculated: a hole of this shape removes 4.335398e-7 m^3",
                CHAMFER_MORE,
            ],
        ),
        (
            to(DepthToArg::Tip),
            vec![
                "10 mm deep to a V bottom of 118 degrees, the depth measured to the tip of the V \
                 bottom on reference plane 1",
                "Calculated: a hole of this shape removes 2.487655e-7 m^3",
            ],
        ),
        (
            to(DepthToArg::Flat),
            vec![
                "10 mm deep to a V bottom of 118 degrees, the depth measured to where the V \
                 bottom starts on reference plane 1",
                "Calculated: a hole of this shape removes 2.997323e-7 m^3",
            ],
        ),
        (
            HoleArgs { cut_diameter: Some(CutDiameterArg::TapDrill), ..tapped() },
            vec![
                "right-hand thread to the full depth of the hole, 10 mm deep with a flat bottom, \
                 cut at the tap drill diameter on reference plane 1",
                "A tapped hole is cut at its thread's tap drill diameter, which Solid Edge gives \
                 when the hole is made, so no volume is calculated yet.",
            ],
        ),
        (
            HoleArgs { thread_clearance: Some(0.1), ..modelled() },
            vec![
                "right-hand modelled thread to the full depth of the hole, 10 mm deep with a flat \
                 bottom, thread clearance 0.1 mm on reference plane 1",
                "A tapped hole is cut at its thread's minor diameter, which Solid Edge gives",
            ],
        ),
    ] {
        let text = hole_dry_run(&prepare_hole(&asked, &reg()).unwrap());
        for expected in said {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    }
    let plain = hole_dry_run(&prepare_hole(&blind(), &reg()).unwrap());
    assert!(!plain.contains("chamfer"), "{plain}");
}

#[test]
fn a_tapped_hole_is_compared_with_a_cylinder_of_the_diameter_it_is_cut_at() {
    for (cut, said, diameter) in [
        (CutDiameterArg::Minor, "cut at the minor diameter 4.9759 mm;", MINOR),
        (
            CutDiameterArg::TapDrill,
            "minor diameter 4.9759 mm, cut at the tap drill diameter 5.1054 mm;",
            TAP_DRILL,
        ),
        (
            CutDiameterArg::Nominal,
            "minor diameter 4.9759 mm, cut at the nominal diameter 6.35 mm;",
            NOMINAL,
        ),
    ] {
        let asked = HoleArgs { cut_diameter: Some(cut), ..tapped() };
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let calculated = PI * (diameter / 2.0).powi(2) * 0.01;
        let text = hole_text(&spec, &removing(calculated, Some(thread_read(false)))).unwrap();
        let volume = volume_words(calculated);
        let volume = format!("Calculated: a hole of this shape removes {volume}");
        for expected in [said, volume.as_str()] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains("only partly met material"), "{cut:?}: {text}");
        let half = removing(calculated / 2.0, Some(thread_read(false)));
        let text = hole_text(&spec, &half).unwrap();
        assert!(text.contains("the hole only partly met material"), "{cut:?}: {text}");
    }
}

#[test]
fn a_cut_diameter_that_was_not_read_leaves_no_calculated_volume() {
    let asked = HoleArgs { cut_diameter: Some(CutDiameterArg::TapDrill), ..tapped() };
    let spec = prepare_hole(&asked, &reg()).unwrap();
    let unread = ThreadRead { tap_drill: None, ..thread_read(false) };
    let text = hole_text(&spec, &removing(CYLINDER / 2.0, Some(unread))).unwrap();
    assert!(text.contains("cut at the tap drill diameter not answered;"), "{text}");
    assert!(text.contains("The thread's tap drill diameter could not be read"), "{text}");
    assert!(!text.contains("only partly met material"), "{text}");
}

#[test]
fn a_chamfer_is_said_and_its_larger_removal_is_not_a_problem() {
    let asked = HoleArgs { start_chamfer: chamfer(1.0, None), ..blind() };
    let spec = prepare_hole(&asked, &reg()).unwrap();
    let text = hole_text(&spec, &removing(CYLINDER * 1.04, None)).unwrap();
    for expected in [
        "Placed 1 simple hole(s) of diameter 6 mm, 10 mm deep with a flat bottom, start chamfer \
         1 mm at 45 degrees in doc-1",
        "Calculated: a hole of this shape removes 2.827433e-7 m^3 (0.017254 in^3) from solid \
         material. A chamfer removes more than that, so only a removal below it is reported.",
        "se_variable_set",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("only partly met material"), "{text}");
    let text = hole_text(&spec, &removing(CYLINDER / 2.0, None)).unwrap();
    assert!(text.contains("the hole only partly met material"), "{text}");
}

#[test]
fn a_thread_clearance_is_said_with_the_modelled_thread() {
    let clear = HoleArgs { thread_clearance: Some(0.1), ..modelled() };
    let chamfered = HoleArgs { start_chamfer: chamfer(1.0, None), ..clear.clone() };
    let plain = PI * (MINOR / 2.0).powi(2) * 0.01;
    for (asked, more) in [
        (clear, "The modelled thread removes more than that, so only a removal below it is"),
        (chamfered, "The modelled thread and a chamfer remove more than that, so only a removal"),
    ] {
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let text = hole_text(&spec, &removing(plain * 1.4, Some(thread_read(true)))).unwrap();
        for expected in [
            "minor diameter 4.9759 mm, the thread modelled in the solid (a physical thread) with \
             a clearance of 0.1 mm; thread depth the full depth of the hole; right-hand.",
            "Calculated: a plain hole at the thread's minor diameter removes 1.944613e-7 m^3",
            more,
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(!text.contains("only partly met material"), "{text}");
    }
}
