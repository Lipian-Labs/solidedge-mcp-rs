// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sweep's checks without Solid Edge: the open chain and its joints, the path length, the
//! section's plane against the measured table, and the volume gained. Sizes are invented.

use std::f64::consts::PI;

use super::*;
use crate::backend::modeling::{KEY_ARC_END, KEY_LINE_END};

/// Metres per millimetre.
const MM: f64 = 0.001;
/// The difference allowed between a computed and an expected length (metres).
const LENGTH_TOLERANCE: f64 = 1e-12;

fn p(x: f64, y: f64) -> Point {
    Point { x: x * MM, y: y * MM }
}

/// A line between two points given in millimetres.
fn line(a: (f64, f64), b: (f64, f64)) -> Element {
    Element::Line { start: p(a.0, a.1), end: p(b.0, b.1) }
}

/// An arc around `c` from `s` counter-clockwise to `e`, in millimetres.
fn arc(c: (f64, f64), s: (f64, f64), e: (f64, f64)) -> Element {
    Element::Arc { centre: p(c.0, c.1), start: p(s.0, s.1), end: p(e.0, e.1) }
}

/// Line 30, arc R20 a quarter turn left, arc R20 a quarter turn back, line 30; it starts and
/// ends along x.
fn s_bend() -> Vec<Element> {
    vec![
        line((0.0, 0.0), (30.0, 0.0)),
        arc((30.0, 20.0), (30.0, 0.0), (50.0, 20.0)),
        arc((70.0, 20.0), (70.0, 40.0), (50.0, 20.0)),
        line((70.0, 40.0), (100.0, 40.0)),
    ]
}

/// Sketch 7 with one loop on `plane`.
fn section(plane: u8) -> SectionSketch {
    SectionSketch { id: SketchId(7), plane, loops: 1 }
}

/// A sweep of a section on `section_plane` along `elements` on `plane`.
fn sweep(section_plane: u8, plane: u8, elements: Vec<Element>) -> Result<SweepSpec, String> {
    let path = PathInput { plane, elements, units: Units::Millimetre };
    SweepSpec::new(DocId(1), section(section_plane), path)
}

#[test]
fn an_s_bend_has_three_tangent_joints_and_its_arc_lengths_count() {
    let spec = sweep(2, 1, s_bend()).unwrap();
    assert_eq!(spec.joints.len(), 3);
    assert!(spec.joints.iter().all(|j| j.tangent), "{:?}", spec.joints);
    assert!(spec.corners().is_empty());
    let expected = (60.0 + 20.0 * PI) * MM;
    assert!((spec.length - expected).abs() <= LENGTH_TOLERANCE, "{}", spec.length);
    assert_eq!((spec.section, spec.section_plane, spec.plane), (SketchId(7), 2, 1));
}

#[test]
fn the_two_arcs_of_an_s_bend_are_joined_at_their_end_key_points() {
    let spec = sweep(2, 1, s_bend()).unwrap();
    let joint = Joint { first: 1, first_key: KEY_ARC_END, second: 2, second_key: KEY_ARC_END };
    assert!(spec.joints.contains(&PathJoint { joint, tangent: true }), "{:?}", spec.joints);
}

#[test]
fn two_lines_at_a_right_angle_meet_in_a_corner() {
    let elements = vec![line((0.0, 0.0), (30.0, 0.0)), line((30.0, 0.0), (30.0, 40.0))];
    let spec = sweep(2, 1, elements).unwrap();
    let joint = Joint { first: 0, first_key: KEY_LINE_END, second: 1, second_key: KEY_LINE_START };
    assert_eq!(spec.joints, [PathJoint { joint, tangent: false }]);
    assert_eq!(spec.corners(), [joint]);
    assert!((spec.length - 70.0 * MM).abs() <= LENGTH_TOLERANCE, "{}", spec.length);
}

#[test]
fn an_arc_is_measured_counter_clockwise_from_start_to_end() {
    // Three quarters of a turn, not the short quarter the other way.
    let elements = vec![arc((0.0, 0.0), (10.0, 0.0), (0.0, -10.0))];
    let spec = sweep(3, 1, elements).unwrap();
    assert!((spec.length - 15.0 * PI * MM).abs() <= LENGTH_TOLERANCE, "{}", spec.length);
}

#[test]
fn a_path_that_is_not_one_open_chain_is_refused() {
    let triangle = |x: f64| {
        vec![
            line((x, 0.0), (x + 10.0, 0.0)),
            line((x + 10.0, 0.0), (x, 10.0)),
            line((x, 10.0), (x, 0.0)),
        ]
    };
    let mut apart = vec![line((0.0, 0.0), (10.0, 0.0))];
    apart.extend(triangle(50.0));
    let circle = Element::Circle { centre: p(0.0, 0.0), radius: 5.0 * MM };
    for (elements, said) in [
        (Vec::new(), "`path.elements` is empty"),
        (vec![line((0.0, 0.0), (10.0, 0.0)), circle], "Element 2 of the path is a circle"),
        (vec![line((5.0, 5.0), (5.0, 5.0))], "element 1 (line) has no length"),
        (triangle(0.0), "The path is closed"),
        (
            vec![line((0.0, 0.0), (10.0, 0.0)), line((11.0, 0.0), (20.0, 0.0))],
            "The path has a gap: 4 ends meet no other end (the start of element 1 (line) at \
             (0 mm, 0 mm), the end of element 1 (line) at (10 mm, 0 mm), the start of element 2",
        ),
        (
            vec![
                line((0.0, 0.0), (10.0, 0.0)),
                line((10.0, 0.0), (20.0, 0.0)),
                line((10.0, 0.0), (10.0, 10.0)),
            ],
            "The path branches: more than two element ends meet at the end of element 1 (line) \
             at (10 mm, 0 mm)",
        ),
        (apart, "more than one piece: element(s) 2, 3, 4 form a closed loop"),
        (
            vec![line((0.0, 0.0), (10.0, 0.0)), line((10.0, 0.0), (5.0, 0.0))],
            "Elements 1 and 2 of the path fold back on each other",
        ),
    ] {
        let err = sweep(2, 1, elements).unwrap_err();
        assert!(err.contains(said), "{said}: {err}");
    }
}

#[test]
fn a_path_takes_at_most_the_element_limit() {
    let step = |i: usize| {
        let x = f64::from(u32::try_from(i).unwrap());
        line((x, 0.0), (x + 1.0, 0.0))
    };
    let at_limit: Vec<Element> = (0..MAX_ELEMENTS).map(step).collect();
    assert!(sweep(2, 1, at_limit).is_ok());
    let over: Vec<Element> = (0..=MAX_ELEMENTS).map(step).collect();
    let err = sweep(2, 1, over).unwrap_err();
    assert!(err.contains("65 path elements given; a path takes at most 64"), "{err}");
}

#[test]
fn a_path_plane_outside_one_to_three_is_refused() {
    for plane in [0, 4] {
        let err = sweep(2, plane, s_bend()).unwrap_err();
        assert!(err.contains(&format!("`path.plane` is {plane}")), "{err}");
    }
}

#[test]
fn a_section_needs_exactly_one_loop() {
    for loops in [0, 2] {
        let section = SectionSketch { id: SketchId(7), plane: 2, loops };
        let path = PathInput { plane: 1, elements: s_bend(), units: Units::Millimetre };
        let err = SweepSpec::new(DocId(1), section, path).unwrap_err();
        assert!(err.contains(&format!("Sketch sketch-7 has {loops} closed loops")), "{err}");
        assert!(err.contains("nested loops are not measured yet"), "{err}");
    }
}

#[test]
fn the_section_plane_follows_the_measured_table() {
    let along_x = || vec![line((0.0, 0.0), (50.0, 0.0))];
    let along_y = || vec![line((0.0, 0.0), (0.0, 50.0))];
    for (plane, x_needs, y_needs) in [(1, 2, 3), (2, 3, 1), (3, 2, 1)] {
        assert_eq!(square_plane(plane, Axis::X), Some(x_needs));
        assert_eq!(square_plane(plane, Axis::Y), Some(y_needs));
        assert!(sweep(x_needs, plane, along_x()).is_ok(), "plane {plane} along x");
        assert!(sweep(y_needs, plane, along_y()).is_ok(), "plane {plane} along y");
    }
    assert_eq!(square_plane(4, Axis::X), None);
}

#[test]
fn a_section_on_the_wrong_plane_is_told_which_plane_it_needs() {
    // A path on plane 1 along x takes a section on plane 2, not 3.
    let err = sweep(3, 1, s_bend()).unwrap_err();
    assert!(err.contains("Sketch sketch-7 lies on plane 3, which is not square"), "{err}");
    let end = "the free end of element 1 runs along the x axis, which takes a section on plane 2";
    assert!(err.contains(end), "{err}");
}

#[test]
fn a_section_on_the_paths_own_plane_is_always_refused() {
    for plane in 1..=3 {
        let err = sweep(plane, plane, s_bend()).unwrap_err();
        assert!(err.contains("the path's own plane"), "{err}");
    }
    let err = sweep(1, 1, s_bend()).unwrap_err();
    assert!(err.contains("along its x axis takes a section on plane 2"), "{err}");
    assert!(err.contains("along its y axis a section on plane 3"), "{err}");
}

#[test]
fn a_path_whose_ends_leave_along_no_axis_is_refused() {
    let err = sweep(2, 1, vec![line((0.0, 0.0), (30.0, 30.0))]).unwrap_err();
    assert!(err.contains("must leave along an axis of its plane"), "{err}");
}

#[test]
fn either_free_end_may_be_the_one_square_to_the_section() {
    // It starts along a diagonal and ends along y: on plane 1 that takes plane 3.
    let elements = vec![line((0.0, 0.0), (30.0, 30.0)), line((30.0, 30.0), (30.0, 80.0))];
    assert!(sweep(3, 1, elements.clone()).is_ok());
    let err = sweep(2, 1, elements).unwrap_err();
    assert!(err.contains("the free end of element 2 runs along the y axis"), "{err}");
}

#[test]
fn an_arc_end_counts_by_its_tangent() {
    // A quarter arc that starts along x and ends along y.
    let quarter = || vec![arc((0.0, 10.0), (0.0, 0.0), (10.0, 10.0))];
    assert!(sweep(2, 1, quarter()).is_ok());
    assert!(sweep(3, 1, quarter()).is_ok());
}

/// A finished sweep with these volumes (cubic metres).
fn done(had_body: bool, before: Option<f64>, after: Option<f64>) -> SweepDone {
    let feature = FeatureDone {
        method: "SweptProtrusions.Add",
        before: Some(1),
        after: Some(2),
        feature: None,
        extent_type: None,
        volume: after,
        volume_accuracy: VolumeAccuracy::Accurate,
        shells: Some(1),
    };
    let (plane_name, tangents_refused) = (None, Vec::new());
    let before_accuracy = VolumeAccuracy::Accurate;
    SweepDone {
        plane_name,
        volume_before: before,
        before_accuracy,
        had_body,
        tangents_refused,
        feature,
    }
}

#[test]
fn the_gain_of_a_new_body_is_its_volume() {
    let made = done(false, None, Some(2.5e-6));
    assert_eq!(made.gain(), Some(2.5e-6));
    assert_eq!(made.added_material(), Some(true));
}

#[test]
fn the_gain_on_a_body_is_the_difference_and_must_pass_the_tolerance() {
    let grown = done(true, Some(1.0e-4), Some(1.2e-4));
    assert!((grown.gain().unwrap() - 0.2e-4).abs() < 1e-15);
    assert_eq!(grown.added_material(), Some(true));
    assert_eq!(done(true, Some(1.0e-4), Some(1.0e-4)).added_material(), Some(false));
    let noise = 1.0e-4 * SWEEP_VOLUME_TOLERANCE / 2.0;
    assert_eq!(done(true, Some(1.0e-4), Some(1.0e-4 + noise)).added_material(), Some(false));
}

#[test]
fn a_volume_that_was_not_read_gives_no_gain() {
    assert_eq!(done(true, None, Some(1.0e-4)).gain(), None);
    assert_eq!(done(true, Some(1.0e-4), None).added_material(), None);
    assert_eq!(done(false, None, None).gain(), None);
}
