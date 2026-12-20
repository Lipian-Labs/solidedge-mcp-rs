// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the angled plane's arguments, checks and texts, and of a sketch on an angled
//! plane. Every name and number is invented, except the constants the code under test
//! compares.

use super::*;

/// A plane 30 degrees from base plane 1 of doc-1 about its line with base plane 2.
fn angled() -> PlaneArgs {
    PlaneArgs {
        offset: None,
        units: None,
        angle: Some(30.0),
        pivot: Some(PlaneArg::Base(2)),
        ..args()
    }
}

#[test]
fn an_angled_plane_is_prepared_with_its_pivot_and_the_side_of_its_sign() {
    let cases = [
        (30.0, PlaneArg::Base(2), PlaneParent::Base(2), NORMAL_SIDE),
        (-30.0, PlaneArg::Base(3), PlaneParent::Base(3), REVERSE_NORMAL_SIDE),
        (200.0, made("plane-2"), PlaneParent::Made(PlaneId(2)), NORMAL_SIDE),
        (45.0, made("plane-4"), PlaneParent::Made(PlaneId(4)), NORMAL_SIDE),
    ];
    for (degrees, pivot, parent, side) in cases {
        let asked = PlaneArgs { angle: Some(degrees), pivot: Some(pivot), ..angled() };
        let spec = prepare_plane(&asked, &reg(), &planes()).unwrap();
        let place = PlanePlacement::Angle { degrees, pivot: parent };
        assert_eq!((spec.from, spec.base, spec.place), (PlaneParent::Base(1), None, place));
        assert_eq!(spec.side(), side, "{degrees}");
        assert!((spec.amount() - degrees.abs().to_radians()).abs() < 1e-12, "{degrees}");
    }
}

#[test]
fn exactly_one_way_to_place_the_plane_must_be_given() {
    let none = PlaneArgs { offset: None, units: None, ..args() };
    let cases = [
        (PlaneArgs { offset: Some(5.0), ..angled() }, "`offset` cannot go with `angle`"),
        (PlaneArgs { angle: Some(30.0), ..args() }, "`offset` cannot go with `angle`"),
        (PlaneArgs { pivot: Some(PlaneArg::Base(2)), ..args() }, "`offset` cannot go with"),
        (PlaneArgs { units: None, ..args() }, "`offset` needs `units`: \"in\" or \"mm\"."),
        (PlaneArgs { units: Some(UnitsArg::Mm), ..angled() }, "`units` goes with `offset` only"),
        (PlaneArgs { pivot: None, ..angled() }, "`angle` needs `pivot`: 1, 2 or 3"),
        (PlaneArgs { angle: None, ..angled() }, "`pivot` goes with `angle` only"),
        (none, "Neither `offset` nor `angle` was given: give `offset` with `units`"),
    ];
    for (asked, expected) in cases {
        let err = prepare_plane(&asked, &reg(), &planes()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn a_bad_angle_or_pivot_is_refused() {
    let cases = [
        (PlaneArgs { angle: Some(0.0), ..angled() }, "the plane would lie on `from`"),
        (PlaneArgs { angle: Some(-180.0), ..angled() }, "the plane would lie on `from`"),
        (PlaneArgs { angle: Some(360.0), ..angled() }, "more than -360 and less than 360"),
        (PlaneArgs { angle: Some(f64::NAN), ..angled() }, "`angle` is NaN degrees"),
        (PlaneArgs { pivot: Some(PlaneArg::Base(4)), ..angled() }, "`pivot` is 4; give 1, 2"),
        (PlaneArgs { pivot: Some(made("Top")), ..angled() }, "`pivot` is \"Top\"; give 1, 2"),
        (PlaneArgs { pivot: Some(made("plane-9")), ..angled() }, "No plane plane-9 was made"),
        (PlaneArgs { pivot: Some(made("plane-3")), ..angled() }, "plane-3 belongs to doc-2"),
        (PlaneArgs { pivot: Some(PlaneArg::Base(1)), ..angled() }, "the same plane as `from`"),
        (PlaneArgs { pivot: Some(made("plane-1")), ..angled() }, "which is parallel to `from`"),
    ];
    for (asked, expected) in cases {
        let err = prepare_plane(&asked, &reg(), &planes()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn the_dry_run_and_the_answer_name_the_angle_the_pivot_and_the_normal() {
    let spec = prepare_plane(&angled(), &reg(), &planes()).unwrap();
    assert_eq!(
        plane_dry_run(&spec),
        "Dry run: a reference plane would be added to doc-1, 30 degrees from reference plane 1 \
         about its line with reference plane 2.\nNothing was sent to Solid Edge and nothing \
         changed.\n"
    );
    let done = PlaneDone { normal: Some([0.49999, -0.00001, 0.86603]), ..good() };
    assert_eq!(
        plane_text(&spec, &done).unwrap(),
        "Plane plane-4, named \"RefPlane_4\", added to doc-1: 30 degrees from reference plane 1 \
         about its line with reference plane 2.\n\
         Read back: made as \"RefPlane_4\", status OK, global. Reference planes: 3 before, 4 \
         after.\n\
         Normal: 0.5, 0, 0.866.\n\
         Next: se_sketch with plane \"plane-4\".\n"
    );
    let unread = plane_text(&spec, &good()).unwrap();
    assert!(unread.contains("after.\nNormal: not answered.\nNext: "), "{unread}");
    // A parallel plane says nothing of its normal.
    let parallel = prepare_plane(&args(), &reg(), &planes()).unwrap();
    assert!(!plane_text(&parallel, &good()).unwrap().contains("Normal"));
}

#[test]
fn a_plane_parallel_to_an_angled_plane_says_so_and_has_no_base_plane() {
    let asked = PlaneArgs { from: made("plane-4"), offset: Some(5.0), ..args() };
    let spec = prepare_plane(&asked, &reg(), &planes()).unwrap();
    assert_eq!((spec.from, spec.base), (PlaneParent::Made(PlaneId(4)), None));
    let dry = plane_dry_run(&spec);
    assert!(dry.contains("5 mm to the right of plane-4 (an angled plane)."), "{dry}");
}

#[test]
fn a_sketch_on_an_angled_plane_plans_the_base_axes_as_any_other() {
    let spec = prepare_sketch_on(&sketch_args(made("plane-4")), &reg(), &planes()).unwrap();
    assert_eq!((spec.plane, spec.on), (None, Some(PlaneId(4))));
    assert_eq!(spec.plane_words(), "plane-4 (an angled plane)");
    let summary = crate::live::modeling::sketch_summary(&spec);
    let start = "doc-1 on plane-4 (an angled plane) would get 0 line(s), 0 arc(s) and 1 \
                 circle(s) in 1 closed loop(s), 2 relation(s) and 1 driving dimension(s)";
    assert!(summary.starts_with(start), "{summary}");
    for axis in ["base y axis", "base x axis"] {
        let line = format!("\n- point on: element 1 centre on the {axis}");
        assert!(summary.contains(&line), "{line}: {summary}");
    }
    assert!(!summary.contains("Left open"), "{summary}");
}

/// A valid sketch registered as sketch-5 on the angled plane-4, fully defined, with
/// `construction_axes` and `frame` as given.
fn angled_sketch_text(construction_axes: bool, frame: Option<SketchFrame>) -> String {
    let spec = prepare_sketch_on(&sketch_args(made("plane-4")), &reg(), &planes()).unwrap();
    let constraints = crate::backend::constraints::ConstraintReport {
        construction_axes,
        under_defined: Some(false),
        ..crate::backend::constraints::ConstraintReport::default()
    };
    let done = SketchDone {
        id: Some(SketchId(5)),
        plane_name: Some("Tilt".to_owned()),
        elements: 1,
        constraints,
        axis: false,
        validation: spec.validation(),
        status: 0,
        leftover: None,
        frame,
    };
    crate::live::modeling::sketch_text(&spec, &done).unwrap()
}

#[test]
fn the_sketch_text_says_how_it_is_located_and_where_its_axes_lie() {
    let frame = SketchFrame {
        origin: [0.0059, 0.0, 0.0141],
        x: [0.0, -1.0, 0.0],
        y: [0.707_11, -0.000_01, -0.707_11],
    };
    let text = angled_sketch_text(true, Some(frame));
    let end = "Solid Edge reports the sketch as fully defined.\n\
               The sketch is located against two fixed construction lines through its origin, \
               along its x and y axes.\n\
               Sketch axes in the part: origin (5.9, 0, 14.1) mm; x along (0, -1, 0); y along \
               (0.7071, 0, -0.7071).\n\
               Next: se_extrude or se_revolve with sketch \"sketch-5\".\n";
    assert!(text.ends_with(end), "{text}");
    // Neither line when the sketch has neither.
    let plain = angled_sketch_text(false, None);
    let end = "fully defined.\nNext: se_extrude or se_revolve with sketch \"sketch-5\".\n";
    assert!(plain.ends_with(end), "{plain}");
}
