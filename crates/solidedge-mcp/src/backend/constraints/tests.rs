// SPDX-License-Identifier: MIT OR Apache-2.0
//! The constraint plan's rules against plain geometry (no Solid Edge).

use super::*;
use crate::backend::modeling::DocId;

fn p(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn line(a: (f64, f64), b: (f64, f64)) -> Element {
    Element::Line { start: p(a.0, a.1), end: p(b.0, b.1) }
}

fn count<T>(items: &[T], f: impl Fn(&T) -> bool) -> usize {
    items.iter().filter(|x| f(x)).count()
}

#[test]
fn a_rectangle_gets_hv_relations_two_lengths_and_a_location() {
    let rect = vec![
        line((0.01, 0.02), (0.05, 0.02)),
        line((0.05, 0.02), (0.05, 0.04)),
        line((0.05, 0.04), (0.01, 0.04)),
        line((0.01, 0.04), (0.01, 0.02)),
    ];
    let spec = SketchSpec::new(DocId(1), 1, rect, None).unwrap();
    let plan = plan(&spec);
    let r = &plan.relations;
    assert_eq!(count(r, |x| matches!(x, Relation::Keypoint(..))), 4);
    assert_eq!(count(r, |x| matches!(x, Relation::Horizontal(_))), 2);
    assert_eq!(count(r, |x| matches!(x, Relation::Vertical(_))), 2);
    let d = &plan.dimensions;
    // Lines 1 and 2 are dimensioned; 3 and 4 are fixed by the closure.
    assert_eq!(
        d.iter().filter(|x| matches!(x, Dimension::Length(_))).collect::<Vec<_>>(),
        [&Dimension::Length(Ref::Element(0)), &Dimension::Length(Ref::Element(1))]
    );
    assert_eq!(count(d, |x| matches!(x, Dimension::Distance { .. })), 2);
    assert_eq!(plan.free.len(), 2, "{:?}", plan.free);
    assert!(plan.needs_base());
}

#[test]
fn a_corner_at_the_origin_is_tied_by_point_on_relations() {
    let rect = vec![
        line((0.0, 0.0), (0.04, 0.0)),
        line((0.04, 0.0), (0.04, 0.02)),
        line((0.04, 0.02), (0.0, 0.02)),
        line((0.0, 0.02), (0.0, 0.0)),
    ];
    let plan = plan(&SketchSpec::new(DocId(1), 1, rect, None).unwrap());
    assert_eq!(count(&plan.relations, |x| matches!(x, Relation::PointOn(_, 0, _))), 2);
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Distance { .. })), 0);
}

#[test]
fn an_annulus_on_an_axis_is_concentric_with_two_diameters() {
    let annulus = vec![
        Element::Circle { centre: p(0.0381, 0.0), radius: 0.015_875 },
        Element::Circle { centre: p(0.0381, 0.0), radius: 0.015 },
    ];
    let axis = Some((p(0.0, -0.0254), p(0.0, 0.0254)));
    let plan = plan(&SketchSpec::new(DocId(1), 3, annulus, axis).unwrap());
    assert_eq!(
        plan.relations,
        [
            Relation::Concentric(Ref::Element(0), Ref::Element(1)),
            Relation::Colinear(Ref::Axis, Ref::BaseY),
            Relation::PointOn(Ref::Element(0), KEY_CENTRE, Ref::BaseX),
        ]
    );
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Diameter(_))), 2);
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Distance { .. })), 2);
    assert_eq!(count(&plan.dimensions, |x| *x == Dimension::Length(Ref::Axis)), 1);
    assert_eq!(plan.dimensions.len(), 5);
}

#[test]
fn a_slanted_section_is_tied_to_its_axis() {
    // A stepped half section along a 45 degree axis.
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let (t, u) = ((-c, c), (c, c));
    let e = (1.5 * c, 1.5 * c);
    let pt = |s: f64, n: f64| (e.0 + s * t.0 + n * u.0, e.1 + s * t.1 + n * u.1);
    let pts =
        [pt(0.0, 0.6), pt(1.0, 0.6), pt(1.0, 0.8), pt(0.4, 0.8), pt(0.4, 0.65), pt(0.0, 0.65)];
    let lines: Vec<Element> = (0..6).map(|i| line(pts[i], pts[(i + 1) % 6])).collect();
    let axis = Some((p(pt(0.0, 0.0).0, pt(0.0, 0.0).1), p(pt(1.0, 0.0).0, pt(1.0, 0.0).1)));
    let plan = plan(&SketchSpec::new(DocId(1), 1, lines, axis).unwrap());
    let r = &plan.relations;
    assert_eq!(count(r, |x| matches!(x, Relation::Keypoint(..))), 6);
    assert_eq!(count(r, |x| matches!(x, Relation::Parallel(Ref::Axis, _))), 3);
    assert_eq!(count(r, |x| matches!(x, Relation::Perpendicular(Ref::Axis, _))), 3);
    let d = &plan.dimensions;
    assert_eq!(count(d, |x| matches!(x, Dimension::Length(Ref::Element(_)))), 4);
    assert_eq!(count(d, |x| matches!(x, Dimension::Length(Ref::Axis))), 1);
    assert_eq!(count(d, |x| matches!(x, Dimension::Angle { to: Ref::Axis, .. })), 1);
    assert_eq!(count(d, |x| matches!(x, Dimension::Distance { .. })), 4);
    assert_eq!(d.len(), 10);
    assert_eq!(r.len(), 12);
}

#[test]
fn tangent_arcs_and_equal_pairs() {
    // A slot: two lines and two half circles, tangent at every joint.
    let slot = vec![
        line((0.0, 0.0), (0.02, 0.0)),
        Element::Arc { centre: p(0.02, 0.005), start: p(0.02, 0.0), end: p(0.02, 0.01) },
        line((0.02, 0.01), (0.0, 0.01)),
        Element::Arc { centre: p(0.0, 0.005), start: p(0.0, 0.01), end: p(0.0, 0.0) },
    ];
    let spec = SketchSpec::new(DocId(1), 1, slot, None).unwrap().with_equal(&[[2, 4]]).unwrap();
    let plan = plan(&spec);
    assert_eq!(count(&plan.relations, |x| matches!(x, Relation::Tangent(..))), 4);
    assert_eq!(count(&plan.relations, |x| matches!(x, Relation::Equal(..))), 1);
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Radius(_))), 1);
    // Mixed loop: both lines dimensioned, flagged as possibly redundant.
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Length(_))), 2);
    assert!(plan.free.iter().any(|f| f.contains("mixes lines and arcs")));
    assert!(
        SketchSpec::new(
            DocId(1),
            1,
            vec![Element::Circle { centre: p(0.0, 0.0), radius: 1.0 }],
            None
        )
        .unwrap()
        .with_equal(&[[1, 1]])
        .is_err()
    );
}

#[test]
fn closure_fixes_two_lengths_or_one_free_line() {
    // Two parallel tapers among horizontal and vertical lines: three direction classes
    // with two or more lines, but closure still fixes only two lengths.
    let pts = [(0.01, 0.02), (0.02, 0.02), (0.03, 0.03), (0.03, 0.04), (0.02, 0.03), (0.01, 0.03)];
    let outline = |pts: &[(f64, f64)]| -> Vec<Element> {
        (0..pts.len()).map(|i| line(pts[i], pts[(i + 1) % pts.len()])).collect()
    };
    let tapered = plan(&SketchSpec::new(DocId(1), 1, outline(&pts), None).unwrap());
    let lengths = |p: &ConstraintPlan| {
        p.dimensions
            .iter()
            .filter_map(|d| match d {
                Dimension::Length(Ref::Element(i)) => Some(*i),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(lengths(&tapered), [0, 1, 2, 3]);
    // One chamfer that nothing follows: it alone is left to the closure.
    let pts = [(0.01, 0.02), (0.04, 0.02), (0.04, 0.03), (0.03, 0.04), (0.01, 0.04)];
    let chamfered = plan(&SketchSpec::new(DocId(1), 1, outline(&pts), None).unwrap());
    assert_eq!(lengths(&chamfered), [0, 1, 3, 4]);
    assert_eq!(count(&chamfered.dimensions, |x| matches!(x, Dimension::Angle { .. })), 0);
}

#[test]
fn a_dimension_must_measure_what_was_drawn() {
    let elements = vec![Element::Circle { centre: p(0.0381, -0.02), radius: 0.01 }];
    let axis = Some((p(0.0, 0.0), p(0.03, 0.04)));
    let spec = SketchSpec::new(DocId(1), 1, elements, axis).unwrap();
    let circle = Ref::Element(0);
    assert!(Dimension::Diameter(circle).measures(&spec, 0.02));
    assert!(!Dimension::Diameter(circle).measures(&spec, 0.01));
    let at = p(0.0381, -0.02);
    let from = |base| Dimension::Distance { base, along: p(0.0, 0.0), to: circle, at };
    assert!(from(Ref::BaseY).measures(&spec, 0.0381));
    assert!(!from(Ref::BaseY).measures(&spec, 0.054_006_75));
    assert!(from(Ref::BaseX).measures(&spec, 0.02));
    let angle = Dimension::Angle { along: p(0.0, 0.0), to: Ref::Axis, at: p(0.015, 0.02) };
    let drawn = (4.0_f64 / 3.0).atan();
    assert!(angle.measures(&spec, drawn));
    assert!(angle.measures(&spec, std::f64::consts::PI - drawn));
    assert!(!angle.measures(&spec, drawn + 0.1));
    assert!(!angle.measures(&spec, f64::NAN));
    assert!(Dimension::Length(Ref::Axis).measures(&spec, 0.05));
}

#[test]
fn a_free_angle_is_reported() {
    // A triangle with one horizontal side and two slanted, non-perpendicular sides.
    let tri = vec![
        line((0.01, 0.01), (0.05, 0.01)),
        line((0.05, 0.01), (0.02, 0.04)),
        line((0.02, 0.04), (0.01, 0.01)),
    ];
    let plan = plan(&SketchSpec::new(DocId(1), 1, tri, None).unwrap());
    assert!(plan.free.iter().any(|f| f.contains("on element 3")), "{:?}", plan.free);
    // Nothing follows the slanted side, so its angle is left to the lengths.
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Angle { .. })), 0);
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Length(_))), 3);
}

#[test]
fn a_hexagon_gets_a_parallel_relation_and_an_angle_for_each_slanted_pair() {
    // Flat sides at the top and bottom, centred on the origin, like a bolt head.
    let corner = |i: u32| {
        let a = f64::from(i) * std::f64::consts::FRAC_PI_3;
        (0.0064 * a.cos(), 0.0064 * a.sin())
    };
    let hexagon = (0..6).map(|i| line(corner(i), corner((i + 1) % 6))).collect();
    let plan = plan(&SketchSpec::new(DocId(1), 1, hexagon, None).unwrap());
    assert_eq!(count(&plan.relations, |x| matches!(x, Relation::Horizontal(_))), 2);
    assert!(plan.relations.contains(&Relation::Parallel(Ref::Element(0), Ref::Element(3))));
    assert!(plan.relations.contains(&Relation::Parallel(Ref::Element(2), Ref::Element(5))));
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Angle { .. })), 2);
    // Every direction is fixed, so the closure gives two of the six lengths.
    assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Length(_))), 4);
}

#[test]
fn without_construction_lines_what_needs_the_base_axes_is_left_open_with_the_cause() {
    let elements = vec![Element::Circle { centre: p(0.02, 0.0), radius: 0.005 }];
    let spec = SketchSpec::new(DocId(1), 1, elements, None).unwrap();
    let mut planned = plan(&spec);
    planned.leave_base_open(&spec, "Relations2d.AddFix failed: refused");
    assert!(!planned.needs_base(), "{planned:?}");
    assert!(planned.relations.is_empty(), "{planned:?}");
    assert_eq!(planned.dimensions, [Dimension::Diameter(Ref::Element(0))]);
    let why = "not added: the construction lines along the sketch's axes could not be made";
    assert_eq!(
        planned.free,
        [
            "construction lines along the sketch's x and y axes: Relations2d.AddFix failed: \
             refused"
                .to_owned(),
            format!("point on: element 1 centre on the base x axis ({why})"),
            format!("distance of element 1 from the base y axis ({why})"),
        ]
    );
}
