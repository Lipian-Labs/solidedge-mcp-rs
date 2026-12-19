// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sweep tool's checks and text, without Solid Edge. Names and sizes are invented.

use std::f64::consts::PI;

use super::*;
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{FeatureDone, VolumeAccuracy};
use crate::backend::{FeatureStatus, ModelingMode, Text};

/// The volume of the swept body in the scripted answers (cubic metres).
const SWEPT: f64 = 6.0e-6;
/// The volume of the body before a scripted sweep onto it (cubic metres).
const BEFORE: f64 = 2.0e-5;

/// doc-1 with sketch-1 and sketch-2, and doc-2 with sketch-3.
fn reg() -> Registered {
    Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: Vec::new(),
        sketches: vec![
            (SketchId(1), DocId(1), false),
            (SketchId(2), DocId(1), false),
            (SketchId(3), DocId(2), false),
            (SketchId(4), DocId(1), false),
        ],
    }
}

/// sketch-1 with one loop on plane 2, sketch-2 with two loops on plane 2, sketch-3 on plane 2;
/// nothing is known of sketch-4.
fn sections() -> Vec<SectionSketch> {
    vec![
        SectionSketch { id: SketchId(1), plane: 2, loops: 1 },
        SectionSketch { id: SketchId(2), plane: 2, loops: 2 },
        SectionSketch { id: SketchId(3), plane: 2, loops: 1 },
    ]
}

fn line(x1: f64, y1: f64, x2: f64, y2: f64) -> ElementArg {
    ElementArg::Line { x1, y1, x2, y2 }
}

/// Line 30, arc R20 a quarter turn, arc R20 a quarter turn back, line 30 (millimetres).
fn s_bend() -> Vec<ElementArg> {
    vec![
        line(0.0, 0.0, 30.0, 0.0),
        ElementArg::Arc { xc: 30.0, yc: 20.0, xs: 30.0, ys: 0.0, xe: 50.0, ye: 20.0 },
        ElementArg::Arc { xc: 70.0, yc: 20.0, xs: 70.0, ys: 40.0, xe: 50.0, ye: 20.0 },
        line(70.0, 40.0, 100.0, 40.0),
    ]
}

/// sketch-1 of doc-1 swept along `elements` on plane 1, in millimetres.
fn args(elements: Vec<ElementArg>) -> SweepArgs {
    SweepArgs {
        document: "doc-1".into(),
        section: "sketch-1".into(),
        path: PathArgs { plane: 1, elements },
        units: UnitsArg::Mm,
        dry_run: None,
    }
}

fn prepared(args: &SweepArgs) -> Result<SweepSpec, String> {
    prepare_sweep(args, &reg(), &sections())
}

/// A finished sweep named `Sweep 1` with `status`, onto a body of `before` when given.
fn done(status: FeatureStatus, before: Option<f64>, after: Option<f64>) -> SweepDone {
    let info = FeatureInfo {
        position: 1,
        read: true,
        name: Some(Text::new("Sweep 1")),
        type_number: None,
        status: Some(status),
        suppressed: Some(false),
        mode: Some(ModelingMode::Ordered),
    };
    let feature = FeatureDone {
        method: "SweptProtrusions.Add",
        before: Some(1),
        after: Some(2),
        feature: Some(info),
        extent_type: None,
        volume: after,
        volume_accuracy: VolumeAccuracy::Accurate,
        shells: Some(1),
    };
    SweepDone {
        plane_name: Some("Top".to_owned()),
        volume_before: before,
        before_accuracy: VolumeAccuracy::Accurate,
        had_body: before.is_some(),
        tangents_refused: Vec::new(),
        feature,
    }
}

#[test]
fn the_path_arrives_in_metres_with_its_length_and_joints() {
    let spec = prepared(&args(s_bend())).unwrap();
    assert_eq!((spec.document, spec.section), (DocId(1), SketchId(1)));
    assert_eq!((spec.section_plane, spec.plane, spec.joints.len()), (2, 1, 3));
    let Element::Arc { centre, start, .. } = spec.elements[1] else { panic!() };
    assert!((centre.y - 0.02).abs() < 1e-12 && (start.x - 0.03).abs() < 1e-12);
    assert!((spec.length - (0.06 + 0.02 * PI)).abs() < 1e-12, "{}", spec.length);
}

#[test]
fn inches_are_converted() {
    let inch = SweepArgs { units: UnitsArg::In, ..args(vec![line(0.0, 0.0, 2.0, 0.0)]) };
    let spec = prepared(&inch).unwrap();
    assert!((spec.length - 0.0508).abs() < 1e-12, "{}", spec.length);
}

#[test]
fn ids_that_do_not_fit_are_refused() {
    for (document, section, said) in [
        ("doc-9", "sketch-1", "No document doc-9 was created"),
        ("Part1", "sketch-1", "give an id se_part_new returned"),
        ("doc-1", "profile", "`section` is \"profile\"; give an id se_sketch returned"),
        ("doc-1", "sketch-9", "No sketch sketch-9 was ended"),
        ("doc-1", "sketch-3", "Sketch sketch-3 belongs to doc-2, not doc-1"),
        ("doc-1", "sketch-4", "The plane of sketch sketch-4 is not known"),
        ("doc-1", "sketch-2", "Sketch sketch-2 has 2 closed loops"),
    ] {
        let wanted =
            SweepArgs { document: document.into(), section: section.into(), ..args(s_bend()) };
        let err = prepared(&wanted).unwrap_err();
        assert!(err.contains(said), "{said}: {err}");
    }
}

#[test]
fn paths_that_are_not_one_open_chain_are_refused() {
    let circle = ElementArg::Circle { xc: 0.0, yc: 0.0, r: 5.0 };
    let closed =
        vec![line(0.0, 0.0, 10.0, 0.0), line(10.0, 0.0, 0.0, 10.0), line(0.0, 10.0, 0.0, 0.0)];
    for (elements, said) in [
        (closed, "The path is closed"),
        (vec![line(0.0, 0.0, 10.0, 0.0), line(12.0, 0.0, 20.0, 0.0)], "The path has a gap"),
        (vec![line(0.0, 0.0, 10.0, 0.0), circle], "Element 2 of the path is a circle"),
        (Vec::new(), "`path.elements` is empty"),
        (vec![line(0.0, 0.0, 30.0, 30.0)], "must leave along an axis of its plane"),
    ] {
        let err = prepared(&args(elements)).unwrap_err();
        assert!(err.contains(said), "{said}: {err}");
    }
}

#[test]
fn a_section_on_the_wrong_plane_is_refused_with_the_plane_it_needs() {
    // Along y on plane 1 takes a section on plane 3; sketch-1 is on plane 2.
    let err = prepared(&args(vec![line(0.0, 0.0, 0.0, 50.0)])).unwrap_err();
    assert!(err.contains("Sketch sketch-1 lies on plane 2, which is not square"), "{err}");
    assert!(err.contains("which takes a section on plane 3"), "{err}");
    let mut own = args(s_bend());
    own.path.plane = 2;
    let err = prepared(&own).unwrap_err();
    assert!(err.contains("the path's own plane"), "{err}");
}

#[test]
fn a_dry_run_says_what_would_be_swept() {
    let text = sweep_dry_run(&prepared(&args(s_bend())).unwrap());
    let expected = "Dry run: sketch-1 (on reference plane 2) would be swept in doc-1 along a \
                    path of 2 line(s) and 2 arc(s) on reference plane 1, 122.831853 mm long. 3 \
                    joint(s) tied, all tangent. The path is not driven by named dimensions yet, \
                    so se_variable_set cannot change it.\nNothing was sent to Solid Edge and \
                    nothing changed.\n";
    assert_eq!(text, expected);
}

#[test]
fn a_first_sweep_reports_its_name_length_volume_and_shells() {
    let spec = prepared(&args(s_bend())).unwrap();
    let text = sweep_text(&spec, &done(FeatureStatus::Ok, None, Some(SWEPT))).unwrap();
    for said in [
        "Swept protrusion in doc-1 through SweptProtrusions.Add.",
        "\"Sweep 1\"",
        "status OK",
        "Body volume: 6.000000e-6 m^3",
        "Body shells: 1 (one connected solid).",
        "Swept sketch-1 (on reference plane 2) along a path of 2 line(s) and 2 arc(s) on \
         reference plane 1, 122.831853 mm long (plane \"Top\").",
        "3 joint(s) tied, all tangent.",
        "The part had no body before: the sweep is its first feature.",
        "Volume gained: 6.000000e-6 m^3",
        "so se_variable_set cannot change it. Look at the part with se_view.",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
}

#[test]
fn a_sweep_onto_a_body_reports_the_volume_before_and_the_gain() {
    let spec = prepared(&args(s_bend())).unwrap();
    let text = sweep_text(&spec, &done(FeatureStatus::Ok, Some(BEFORE), Some(BEFORE + SWEPT)));
    let text = text.unwrap();
    assert!(text.contains("Body volume before the sweep: 2.000000e-5 m^3"), "{text}");
    assert!(text.contains("Volume gained: 6.000000e-6 m^3"), "{text}");
    assert!(!text.contains("approximate"), "{text}");
    let mut coarse = done(FeatureStatus::Ok, Some(BEFORE), Some(BEFORE + SWEPT));
    coarse.before_accuracy = VolumeAccuracy::Approximate;
    let text = sweep_text(&spec, &coarse).unwrap();
    assert!(text.contains("before the sweep: 2.000000e-5 m^3 (1.220475 in^3) (approximate)."));
    assert!(text.contains("Volume gained: 6.000000e-6 m^3 (0.366142 in^3) (approximate)."));
}

#[test]
fn corners_are_named_with_the_note_about_the_volume() {
    let bent = vec![line(0.0, 0.0, 30.0, 0.0), line(30.0, 0.0, 30.0, 40.0)];
    let spec = prepared(&args(bent)).unwrap();
    let text = sweep_text(&spec, &done(FeatureStatus::Ok, None, Some(SWEPT))).unwrap();
    let said = "1 joint(s) tied; corner(s), not tangent, between elements 1 and 2. The sweep is \
                mitred at a corner, so its volume is not the section's area times the path's \
                length.";
    assert!(text.contains(said), "{text}");
    assert!(sweep_dry_run(&spec).contains(said));
}

#[test]
fn a_single_element_has_no_joints() {
    let spec = prepared(&args(vec![line(0.0, 0.0, 50.0, 0.0)])).unwrap();
    let text = sweep_text(&spec, &done(FeatureStatus::Ok, None, Some(SWEPT))).unwrap();
    assert!(text.contains("The path is one element: it has no joints."), "{text}");
}

#[test]
fn refused_tangent_relations_are_listed() {
    let spec = prepared(&args(s_bend())).unwrap();
    let mut made = done(FeatureStatus::Ok, None, Some(SWEPT));
    made.tangents_refused = vec!["path elements 2 and 3: refused".to_owned()];
    let text = sweep_text(&spec, &made).unwrap();
    let said = "Tangent relations refused (the ends are tied all the same): path elements 2 \
                and 3: refused.";
    assert!(text.contains(said), "{text}");
}

#[test]
fn a_sweep_that_is_not_confirmed_is_an_error() {
    let spec = prepared(&args(s_bend())).unwrap();
    for (made, said) in [
        (done(FeatureStatus::Warned, None, Some(SWEPT)), "status warned"),
        (done(FeatureStatus::Ok, Some(BEFORE), Some(BEFORE)), "Volume gained: none"),
        (done(FeatureStatus::Ok, Some(BEFORE), None), "Volume gained: unknown"),
        (done(FeatureStatus::Ok, None, None), "Volume gained: unknown"),
    ] {
        let err = sweep_text(&spec, &made).unwrap_err();
        assert!(err.contains(said), "{said}: {err}");
        assert!(err.contains("The sweep is not confirmed"), "{err}");
        assert!(!err.contains("Look at the part with se_view"), "{err}");
    }
}
