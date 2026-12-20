// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the plane tool's arguments, checks and text, and of `se_sketch`'s plane argument.
//! Every name and number is invented, except the constants the code under test compares.

use serde_json::json;

use super::*;
use crate::backend::modeling::plane::{NORMAL_SIDE, REVERSE_NORMAL_SIDE};
use crate::backend::modeling::{Element, SketchId};
use crate::live::modeling::ElementArg;

/// The status number of an OK feature, and of a failed one.
const STATUS_OK: i64 = 1_216_476_310;
const STATUS_FAILED: i64 = 1_216_476_311;

/// doc-1 and doc-2, both parts.
fn reg() -> Registered {
    Registered { documents: vec![DocId(1), DocId(2)], ..Registered::default() }
}

/// plane-1 (parallel to base plane 1) and plane-2 (parallel to base plane 3) of doc-1,
/// plane-3 of doc-2, and plane-4 of doc-1, an angled plane.
fn planes() -> Vec<MadePlane> {
    vec![
        MadePlane { id: PlaneId(1), document: DocId(1), base: Some(1) },
        MadePlane { id: PlaneId(2), document: DocId(1), base: Some(3) },
        MadePlane { id: PlaneId(3), document: DocId(2), base: Some(2) },
        MadePlane { id: PlaneId(4), document: DocId(1), base: None },
    ]
}

/// A plane 50 mm to the right of base plane 1 of doc-1, with no name.
fn args() -> PlaneArgs {
    PlaneArgs {
        document: "doc-1".into(),
        from: PlaneArg::Base(1),
        offset: Some(50.0),
        units: Some(UnitsArg::Mm),
        angle: None,
        pivot: None,
        name: None,
        dry_run: None,
    }
}

fn made(id: &str) -> PlaneArg {
    PlaneArg::Made(id.to_owned())
}

/// A good plane registered as plane-4, read back as `RefPlane_4`.
fn good() -> PlaneDone {
    PlaneDone {
        id: Some(PlaneId(4)),
        made_name: Some("RefPlane_4".to_owned()),
        name: Some("RefPlane_4".to_owned()),
        name_refused: None,
        status: Some(STATUS_OK),
        global: Some(true),
        count_before: Some(3),
        count_after: Some(4),
        removal: None,
        normal: None,
    }
}

fn sketch_args(plane: PlaneArg) -> SketchArgs {
    SketchArgs {
        document: "doc-1".into(),
        plane,
        units: UnitsArg::Mm,
        elements: vec![ElementArg::Circle { xc: 0.0, yc: 0.0, r: 5.0 }],
        axis: None,
        equal: None,
        dimension_names: None,
        dry_run: None,
    }
}

#[test]
fn a_plane_from_a_base_plane_or_a_made_plane_is_prepared_in_metres() {
    let cases = [
        (PlaneArg::Base(1), 50.0, PlaneParent::Base(1), 1, NORMAL_SIDE),
        (PlaneArg::Base(3), -50.0, PlaneParent::Base(3), 3, REVERSE_NORMAL_SIDE),
        (made("plane-2"), 50.0, PlaneParent::Made(PlaneId(2)), 3, NORMAL_SIDE),
        (made("plane-1"), -50.0, PlaneParent::Made(PlaneId(1)), 1, REVERSE_NORMAL_SIDE),
    ];
    for (from, offset, parent, base, side) in cases {
        let asked = PlaneArgs { from, offset: Some(offset), ..args() };
        let spec = prepare_plane(&asked, &reg(), &planes()).unwrap();
        let expected = (DocId(1), parent, Some(base));
        assert_eq!((spec.document, spec.from, spec.base), expected, "{asked:?}");
        assert_eq!(spec.side(), side, "{asked:?}");
        assert!((spec.amount() - 0.05).abs() < 1e-12, "{asked:?}: {}", spec.amount());
    }
    let inches = PlaneArgs { offset: Some(-2.0), units: Some(UnitsArg::In), ..args() };
    let spec = prepare_plane(&inches, &reg(), &planes()).unwrap();
    let PlanePlacement::Offset { metres, .. } = spec.place else { panic!("{spec:?}") };
    assert!((metres + 0.0508).abs() < 1e-12, "{metres}");
}

#[test]
fn a_bad_document_parent_offset_or_name_is_refused() {
    let cases = [
        (PlaneArgs { document: "doc-9".into(), ..args() }, "No document doc-9"),
        (PlaneArgs { document: "Part1".into(), ..args() }, "give an id se_part_new returned"),
        (PlaneArgs { from: PlaneArg::Base(0), ..args() }, "`from` is 0; give 1, 2 or 3"),
        (PlaneArgs { from: PlaneArg::Base(4), ..args() }, "`from` is 4; give 1, 2 or 3"),
        (PlaneArgs { from: made("Top"), ..args() }, "`from` is \"Top\"; give 1, 2 or 3"),
        (PlaneArgs { from: made("sketch-1"), ..args() }, "or the id of a plane se_plane made"),
        (PlaneArgs { from: made(&format!("plane-1{}", " ".repeat(40))), ..args() }, "; give 1, 2"),
        (PlaneArgs { from: made("plane-9"), ..args() }, "No plane plane-9 was made"),
        (PlaneArgs { from: made("plane-3"), ..args() }, "Plane plane-3 belongs to doc-2"),
        (PlaneArgs { offset: Some(0.0), ..args() }, "0 mm; give a distance that is not zero"),
        (PlaneArgs { offset: Some(f64::NAN), ..args() }, "`offset` is NaN mm"),
        (PlaneArgs { offset: Some(200_000.0), ..args() }, "at most 100 m"),
        (PlaneArgs { name: Some("  ".into()), ..args() }, "`name` must be 1 to 64 characters"),
        (PlaneArgs { name: Some("a\tb".into()), ..args() }, "`name` must be 1 to 64 characters"),
    ];
    for (asked, expected) in cases {
        let err = prepare_plane(&asked, &reg(), &planes()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
    let no_planes = prepare_plane(&PlaneArgs { from: made("plane-1"), ..args() }, &reg(), &[]);
    assert!(no_planes.unwrap_err().contains("known: none"));
}

#[test]
fn an_opened_assembly_is_refused() {
    let mut registered = reg();
    registered.opened.push((DocId(2), crate::backend::DocumentKind::Assembly));
    let asked = PlaneArgs { document: "doc-2".into(), ..args() };
    let err = prepare_plane(&asked, &registered, &planes()).unwrap_err();
    assert!(err.starts_with("doc-2 is an opened "), "{err}");
    assert!(err.ends_with("this tool works only on a part. Nothing was sent."), "{err}");
}

#[test]
fn the_dry_run_names_the_place_and_the_name() {
    let spec = prepare_plane(&args(), &reg(), &planes()).unwrap();
    assert_eq!(
        plane_dry_run(&spec),
        "Dry run: a reference plane would be added to doc-1, 50 mm to the right of reference \
         plane 1.\nNothing was sent to Solid Edge and nothing changed.\n"
    );
    let asked = PlaneArgs {
        from: made("plane-2"),
        offset: Some(-0.5),
        units: Some(UnitsArg::In),
        name: Some("Top of post".into()),
        ..args()
    };
    let spec = prepare_plane(&asked, &reg(), &planes()).unwrap();
    assert_eq!(
        plane_dry_run(&spec),
        "Dry run: a reference plane would be added to doc-1, 0.5 in to the left of plane-2 \
         (parallel to reference plane 3), named \"Top of post\".\nNothing was sent to Solid \
         Edge and nothing changed.\n"
    );
}

#[test]
fn a_good_plane_answers_its_id_name_parent_offset_and_the_next_step() {
    let spec = prepare_plane(&args(), &reg(), &planes()).unwrap();
    assert_eq!(
        plane_text(&spec, &good()).unwrap(),
        "Plane plane-4, named \"RefPlane_4\", added to doc-1: 50 mm to the right of reference \
         plane 1.\n\
         Read back: made as \"RefPlane_4\", status OK, global. Reference planes: 3 before, 4 \
         after.\n\
         Next: se_sketch with plane \"plane-4\".\n"
    );
}

#[test]
fn a_name_that_was_put_refused_or_read_back_differently_is_told() {
    let asked = PlaneArgs { name: Some("Top of post".into()), ..args() };
    let spec = prepare_plane(&asked, &reg(), &planes()).unwrap();
    let named = PlaneDone { name: Some("Top of post".to_owned()), ..good() };
    let text = plane_text(&spec, &named).unwrap();
    assert!(text.starts_with("Plane plane-4, named \"Top of post\", added to doc-1"), "{text}");
    assert!(text.contains("made as \"RefPlane_4\""), "{text}");
    assert!(!text.contains("refused") && !text.contains("was put, but"), "{text}");

    let refused = PlaneDone { name_refused: Some("RefPlane.Name (put) failed".into()), ..good() };
    let text = plane_text(&spec, &refused).unwrap();
    let expected = "Solid Edge refused the name \"Top of post\" (RefPlane.Name (put) failed); \
                    the plane keeps its own.\n";
    assert!(text.contains(expected), "{text}");
    assert!(text.starts_with("Plane plane-4, named \"RefPlane_4\""), "{text}");

    let other = PlaneDone { name: Some("Plane 4".to_owned()), ..good() };
    let text = plane_text(&spec, &other).unwrap();
    let expected = "The name \"Top of post\" was put, but the plane's name reads \"Plane 4\".\n";
    assert!(text.contains(expected), "{text}");
}

#[test]
fn a_plane_that_read_back_wrong_is_an_error_that_says_what_became_of_it() {
    let spec = prepare_plane(&args(), &reg(), &planes()).unwrap();
    let kept = Err("RefPlane.Delete failed".to_owned());
    let cases = [
        (
            (Some(STATUS_OK), Some(false), Some(Ok(()))),
            "status OK, not global (a hidden local plane). It was not registered and was \
             deleted again.",
        ),
        (
            (Some(STATUS_FAILED), Some(true), Some(Ok(()))),
            "status failed, global. It was not registered and was deleted again.",
        ),
        (
            (None, None, Some(kept)),
            "status unknown, not known to be global. It was not registered and could not be \
             deleted (RefPlane.Delete failed).",
        ),
        (
            (Some(STATUS_OK), Some(false), None),
            "status OK, not global (a hidden local plane). It was not registered and stays in \
             the document.",
        ),
    ];
    for ((status, global, removal), expected) in cases {
        let done = PlaneDone { id: None, status, global, removal, ..good() };
        let err = plane_text(&spec, &done).unwrap_err();
        let start = "The plane 50 mm to the right of reference plane 1 in doc-1 did not read \
                     back as a real reference plane: ";
        assert_eq!(err, format!("{start}{expected}\n"));
    }
}

#[test]
fn unread_counts_and_names_are_shown_as_unknown() {
    let spec = prepare_plane(&args(), &reg(), &planes()).unwrap();
    let done = PlaneDone { made_name: None, name: None, count_after: None, ..good() };
    let text = plane_text(&spec, &done).unwrap();
    assert!(text.starts_with("Plane plane-4, named (name unknown), added"), "{text}");
    assert!(text.contains("made as (name unknown)"), "{text}");
    assert!(text.contains("Reference planes: 3 before, unknown after."), "{text}");
}

#[test]
fn a_sketch_takes_a_base_plane_number_or_a_made_plane_id() {
    let cases = [
        (PlaneArg::Base(3), 3, None, "reference plane 3"),
        (made("plane-1"), 1, Some(PlaneId(1)), "plane-1 (parallel to reference plane 1)"),
        (made("plane-2"), 3, Some(PlaneId(2)), "plane-2 (parallel to reference plane 3)"),
    ];
    for (plane, base, on, words) in cases {
        let spec = prepare_sketch_on(&sketch_args(plane), &reg(), &planes()).unwrap();
        assert_eq!((spec.plane, spec.on), (Some(base), on), "{words}");
        assert_eq!(spec.plane_words(), words);
        let Some(Element::Circle { radius, .. }) = spec.elements.first() else { panic!() };
        assert!((radius - 0.005).abs() < 1e-12, "{radius}");
        let summary = crate::live::modeling::sketch_summary(&spec);
        let start = format!("doc-1 on {words} would get 0 line(s)");
        assert!(summary.starts_with(&start), "{summary}");
    }
}

#[test]
fn a_sketch_on_an_unknown_plane_or_one_of_another_document_is_refused() {
    let cases = [
        (PlaneArg::Base(0), "`plane` is 0; give 1, 2 or 3 (a base reference plane)"),
        (PlaneArg::Base(7), "`plane` is 7; give 1, 2 or 3 (a base reference plane)"),
        (made("plane-9"), "No plane plane-9 was made in this session (known: plane-1, plane-2,"),
        (made("plane-3"), "Plane plane-3 belongs to doc-2, not doc-1."),
        (made("top"), "`plane` is \"top\"; give 1, 2 or 3"),
        (made("sketch-1"), "or the id of a plane se_plane made, like plane-1."),
    ];
    for (plane, expected) in cases {
        let err = prepare_sketch_on(&sketch_args(plane), &reg(), &planes()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
    // Without the made planes, as `prepare_sketch` checks, no plane id is known.
    let err = crate::live::modeling::prepare_sketch(&sketch_args(made("plane-1")), &reg());
    assert!(err.unwrap_err().contains("known: none"));
}

#[test]
fn the_sketch_text_names_the_made_plane() {
    let spec = prepare_sketch_on(&sketch_args(made("plane-1")), &reg(), &planes()).unwrap();
    let done = crate::backend::modeling::SketchDone {
        id: Some(SketchId(5)),
        plane_name: Some("Top of post".to_owned()),
        elements: 1,
        constraints: crate::backend::constraints::ConstraintReport::default(),
        axis: false,
        validation: spec.validation(),
        status: 0,
        leftover: None,
        frame: None,
    };
    let text = crate::live::modeling::sketch_text(&spec, &done).unwrap();
    let start = "Sketch sketch-5 on plane-1 (parallel to reference plane 1) (\"Top of post\") \
                 of doc-1: 1 element(s)";
    assert!(text.starts_with(start), "{text}");
}

#[test]
fn the_plane_argument_reads_a_number_or_a_string() {
    let number: SketchArgs = serde_json::from_value(json!({
        "document": "doc-1", "plane": 2, "units": "mm",
        "elements": [{"type": "circle", "xc": 0, "yc": 0, "r": 5}]
    }))
    .unwrap();
    assert_eq!(number.plane, PlaneArg::Base(2));
    let id: PlaneArgs = serde_json::from_value(json!({
        "document": "doc-1", "from": "plane-1", "offset": -12.5, "units": "in"
    }))
    .unwrap();
    assert_eq!((id.from, id.offset), (made("plane-1"), Some(-12.5)));
    for bad in [json!(1.5), json!(-1), json!(300), json!(true), json!(null)] {
        let asked = json!({"document": "doc-1", "from": bad, "offset": 1, "units": "mm"});
        assert!(serde_json::from_value::<PlaneArgs>(asked.clone()).is_err(), "{asked}");
    }
}

mod angled;
