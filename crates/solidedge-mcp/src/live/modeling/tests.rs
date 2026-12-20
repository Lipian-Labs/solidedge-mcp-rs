// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the modeling tools' arguments, checks and text.

use super::*;
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{Extent, VolumeAccuracy};

mod extents;

fn reg() -> Registered {
    Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: Vec::new(),
        sketches: vec![(SketchId(1), DocId(1), true), (SketchId(2), DocId(1), false)],
    }
}

fn sketch_args(elements: Vec<ElementArg>) -> SketchArgs {
    SketchArgs {
        document: "doc-1".into(),
        plane: PlaneArg::Base(3),
        units: UnitsArg::In,
        elements,
        axis: None,
        equal: None,
        dimension_names: None,
        dry_run: Some(true),
    }
}

#[test]
fn sketches_convert_units_and_check_ids() {
    let args = sketch_args(vec![ElementArg::Circle { xc: 1.5, yc: 0.0, r: 0.625 }]);
    let spec = prepare_sketch(&args, &reg()).unwrap();
    let Element::Circle { centre, radius } = spec.elements[0] else { panic!() };
    assert!((centre.x - 0.0381).abs() < 1e-12 && (radius - 0.015_875).abs() < 1e-12);
    let mut mm = args.clone();
    mm.units = UnitsArg::Mm;
    let Element::Circle { radius, .. } = prepare_sketch(&mm, &reg()).unwrap().elements[0] else {
        panic!()
    };
    assert!((radius - 0.000_625).abs() < 1e-15);
    for (doc, expected) in [
        ("doc-9", "No document doc-9"),
        ("Part1", "give an id se_part_new returned"),
        ("", "give an id"),
    ] {
        let mut a = args.clone();
        a.document = doc.into();
        assert!(prepare_sketch(&a, &reg()).unwrap_err().contains(expected), "{doc}");
    }
    let empty = Registered::default();
    assert!(prepare_sketch(&args, &empty).unwrap_err().contains("known: none"));
}

#[test]
fn an_opened_document_that_is_no_part_is_refused_before_anything_is_sent() {
    let mut registered = reg();
    registered.documents.push(DocId(3));
    registered.opened.push((DocId(3), crate::backend::DocumentKind::Assembly));
    let mut args = sketch_args(vec![ElementArg::Circle { xc: 1.5, yc: 0.0, r: 0.625 }]);
    args.document = "doc-3".into();
    assert_eq!(
        prepare_sketch(&args, &registered).unwrap_err(),
        "doc-3 is an opened assembly document; this tool works only on a part. Nothing was sent."
    );
    registered.opened.push((DocId(2), crate::backend::DocumentKind::Part));
    args.document = "doc-2".into();
    assert!(prepare_sketch(&args, &registered).is_ok());
}

#[test]
fn features_check_sketch_ownership_axes_and_ranges() {
    let ex = |doc: &str, sketch: &str, distance: f64| ExtrudeArgs {
        document: doc.into(),
        sketch: sketch.into(),
        distance: Some(distance),
        units: Some(UnitsArg::Mm),
        through_all: None,
        through_next: None,
        from_plane: None,
        to_plane: None,
        side: None,
        dry_run: None,
    };
    let spec = prepare_extrude(&ex("doc-1", "sketch-2", 10.0), &reg()).unwrap();
    let Extent::Finite(distance) = spec.extent else { panic!("{spec:?}") };
    assert!((distance - 0.01).abs() < 1e-12);
    assert_eq!(spec.side, Side::Right);
    assert!(
        prepare_extrude(&ex("doc-2", "sketch-1", 1.0), &reg())
            .unwrap_err()
            .contains("belongs to doc-1")
    );
    assert!(
        prepare_extrude(&ex("doc-1", "sketch-7", 1.0), &reg()).unwrap_err().contains("No sketch")
    );
    assert!(prepare_extrude(&ex("doc-1", "sketch-1", 0.0), &reg()).is_err());
    let rev = |sketch: &str, angle_deg: f64| RevolveArgs {
        document: "doc-1".into(),
        sketch: sketch.into(),
        angle_deg,
        side: Some(SideArg::Symmetric),
        dry_run: None,
    };
    let spec = prepare_revolve(&rev("sketch-1", 90.0), &reg()).unwrap();
    assert_eq!(spec.side, Side::Symmetric);
    assert!(prepare_revolve(&rev("sketch-2", 90.0), &reg()).unwrap_err().contains("no axis"));
    assert!(prepare_revolve(&rev("sketch-1", 0.0), &reg()).is_err());
    assert!(prepare_revolve(&rev("sketch-1", 400.0), &reg()).is_err());
}

#[test]
fn the_dry_run_of_a_new_part_says_when_the_registry_is_full() {
    assert_eq!(part_dry_run(&reg()), "a new part document would be created.");
    let full = Registered {
        documents: (1..=6).map(DocId).collect(),
        opened: Vec::new(),
        sketches: Vec::new(),
    };
    let text = part_dry_run(&full);
    assert!(text.contains("only if one of the 6 documents"), "{text}");
    assert!(text.contains("doc-6") && text.contains("se_close"), "{text}");
}

/// A sketch on plane 3 of doc-1 whose profile `Profile.End` refused, with `leftover`.
fn refused_sketch(leftover: Option<Leftover>) -> Result<String, String> {
    let circle = Element::Circle { centre: Point { x: 0.0, y: 0.0 }, radius: 0.01 };
    let spec = SketchSpec::new(DocId(1), 3, vec![circle], None).unwrap();
    let done = SketchDone {
        id: None,
        plane_name: None,
        elements: 1,
        constraints: ConstraintReport::default(),
        axis: false,
        validation: spec.validation(),
        status: 1,
        leftover,
        frame: None,
    };
    sketch_text(&spec, &done)
}

#[test]
fn a_refused_profile_says_what_became_of_the_unfinished_sketch() {
    let removed = refused_sketch(Some(Leftover::Removed)).unwrap_err();
    assert!(removed.contains("It was not registered; the unfinished sketch was removed."));
    let kept = refused_sketch(Some(Leftover::Kept("ProfileSet.Delete failed".to_owned())));
    let kept = kept.unwrap_err();
    assert!(
        kept.contains("the unfinished sketch could not be removed (ProfileSet.Delete failed)."),
        "{kept}"
    );
}

#[test]
fn a_feature_that_is_not_ok_is_an_error() {
    let feature = |status| FeatureInfo {
        position: 1,
        read: true,
        name: Some(crate::backend::Text::new("Revolve 1")),
        type_number: None,
        status: Some(status),
        suppressed: Some(false),
        mode: Some(ModelingMode::Ordered),
    };
    let done = |status, before, after| FeatureDone {
        method: "Models.AddFiniteRevolvedProtrusion",
        before: Some(before),
        after: Some(after),
        feature: Some(feature(status)),
        extent_type: None,
        volume: Some(1.0e-5),
        volume_accuracy: VolumeAccuracy::Accurate,
        shells: Some(1),
    };
    let ok = feature_text("Revolve", DocId(1), &done(FeatureStatus::Ok, 1, 2)).unwrap();
    assert!(ok.contains("status OK") && ok.contains("1 entries before, 2 after"), "{ok}");
    assert!(ok.contains("Body volume: 1.000000e-5 m^3 (0.610237 in^3).\n"), "{ok}");
    let mut coarse = done(FeatureStatus::Ok, 1, 2);
    coarse.volume_accuracy = VolumeAccuracy::Approximate;
    let coarse = feature_text("Revolve", DocId(1), &coarse).unwrap();
    let said = "Body volume: 1.000000e-5 m^3 (0.610237 in^3) (approximate).\n";
    assert!(coarse.contains(said), "{coarse}");
    let failed = feature_text("Revolve", DocId(1), &done(FeatureStatus::Failed, 1, 2));
    assert!(failed.unwrap_err().contains("status failed"));
    let same = feature_text("Revolve", DocId(1), &done(FeatureStatus::Ok, 2, 2));
    assert!(same.unwrap_err().contains("No new entry"));
}
