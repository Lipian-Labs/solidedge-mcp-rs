// SPDX-License-Identifier: MIT OR Apache-2.0
//! The modeling data's checks: ids, units, angles and sketch geometry (no Solid Edge).

use super::*;

fn p(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn line(a: (f64, f64), b: (f64, f64)) -> Element {
    Element::Line { start: p(a.0, a.1), end: p(b.0, b.1) }
}

#[test]
fn ids_parse_and_print() {
    assert_eq!(DocId::parse("doc-3"), Some(DocId(3)));
    assert_eq!(DocId(3).to_string(), "doc-3");
    assert_eq!(SketchId::parse(" sketch-12 "), Some(SketchId(12)));
    for bad in ["doc-", "doc-x", "doc--1", "sketch-1", "doc-1234567890", "Doc-1"] {
        assert_eq!(DocId::parse(bad), None, "{bad}");
    }
}

#[test]
fn units_lengths_and_angles() {
    assert!((length(2.0, Units::Inch, "d").unwrap() - 0.0508).abs() < 1e-12);
    assert!((length(25.0, Units::Millimetre, "d").unwrap() - 0.025).abs() < 1e-12);
    assert!(length(0.0, Units::Inch, "d").is_err());
    assert!(length(-1.0, Units::Inch, "d").is_err());
    assert!(length(f64::NAN, Units::Inch, "d").is_err());
    assert!(length(1e6, Units::Millimetre, "d").is_err());
    assert!((angle(90.0).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    assert!(angle(360.0).is_ok());
    assert!(angle(0.0).is_err());
    assert!(angle(360.5).is_err());
    assert_eq!(Side::default().constant(), 2);
    assert_eq!(Side::Left.constant(), 1);
    assert_eq!(Side::Symmetric.constant(), 3);
}

#[test]
fn a_closed_rectangle_has_four_joints_and_one_loop() {
    let rect = vec![
        line((0.0, 0.0), (1.0, 0.0)),
        line((1.0, 0.0), (1.0, 1.0)),
        line((1.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
    ];
    let spec = SketchSpec::new(DocId(1), 3, rect, None).unwrap();
    assert_eq!(spec.joints.len(), 4);
    assert_eq!(spec.loops, 1);
    assert_eq!(spec.validation(), PROFILE_CLOSED);
    assert!(spec.joints.contains(&Joint {
        first: 0,
        first_key: KEY_LINE_END,
        second: 1,
        second_key: KEY_LINE_START
    }));
}

#[test]
fn two_circles_are_two_loops_and_allow_nesting() {
    let annulus = vec![
        Element::Circle { centre: p(0.04, 0.0), radius: 0.01 },
        Element::Circle { centre: p(0.04, 0.0), radius: 0.009 },
    ];
    let axis = Some((p(0.0, -0.01), p(0.0, 0.01)));
    let spec = SketchSpec::new(DocId(1), 3, annulus, axis).unwrap();
    assert!(spec.joints.is_empty());
    assert_eq!(spec.loops, 2);
    assert_eq!(spec.validation(), PROFILE_CLOSED | PROFILE_ALLOW_NESTED);
}

#[test]
fn a_line_and_an_arc_close_a_half_disc() {
    let half = vec![
        line((-1.0, 0.0), (1.0, 0.0)),
        Element::Arc { centre: p(0.0, 0.0), start: p(1.0, 0.0), end: p(-1.0, 0.0) },
    ];
    let spec = SketchSpec::new(DocId(1), 1, half, None).unwrap();
    assert_eq!(spec.joints.len(), 2);
    assert!(
        spec.joints
            .iter()
            .any(|j| j.first_key == KEY_LINE_END && j.second == 1 && j.second_key == KEY_ARC_START)
    );
}

/// Elements, axis, and a part of the expected refusal.
type Case = (Vec<Element>, Option<(Point, Point)>, &'static str);

#[test]
fn bad_geometry_is_refused_before_anything_is_sent() {
    let cases: Vec<Case> = vec![
        (vec![], None, "is empty"),
        (vec![line((0.0, 0.0), (0.0, 0.0))], None, "has no length"),
        (vec![line((0.0, 0.0), (1.0, 0.0)), line((1.0, 0.0), (0.0, 0.5))], None, "not closed"),
        (vec![Element::Circle { centre: p(0.0, 0.0), radius: 0.0 }], None, "radius above zero"),
        (
            vec![Element::Arc { centre: p(0.0, 0.0), start: p(1.0, 0.0), end: p(0.0, 2.0) }],
            None,
            "not on one radius",
        ),
        (vec![line((0.0, 0.0), (f64::NAN, 0.0))], None, "not a finite number"),
        (
            vec![Element::Circle { centre: p(0.0, 0.0), radius: 1.0 }],
            Some((p(1.0, 1.0), p(1.0, 1.0))),
            "degenerate",
        ),
        (
            vec![
                line((0.0, 0.0), (1.0, 0.0)),
                line((1.0, 0.0), (0.0, 1.0)),
                line((0.0, 1.0), (0.0, 0.0)),
                line((1.0, 0.0), (2.0, 0.0)),
            ],
            None,
            "More than two",
        ),
        (
            (0..=MAX_ELEMENTS)
                .map(|_| Element::Circle { centre: p(0.0, 0.0), radius: 1.0 })
                .collect(),
            None,
            "at most 64",
        ),
    ];
    for (elements, axis, expected) in cases {
        let err = SketchSpec::new(DocId(1), 1, elements, axis).unwrap_err();
        assert!(err.contains(expected), "{err} / {expected}");
    }
    let circle = vec![Element::Circle { centre: p(0.0, 0.0), radius: 1.0 }];
    assert!(SketchSpec::new(DocId(1), 0, circle.clone(), None).unwrap_err().contains("1, 2 or 3"));
    assert!(SketchSpec::new(DocId(1), 4, circle, None).is_err());
}

#[test]
fn registered_lookups() {
    let reg = Registered {
        documents: vec![DocId(1)],
        opened: Vec::new(),
        sketches: vec![(SketchId(1), DocId(1), true)],
    };
    assert!(reg.has_document(DocId(1)));
    assert!(!reg.has_document(DocId(2)));
    assert_eq!(reg.sketch(SketchId(1)), Some((DocId(1), true)));
    assert_eq!(reg.sketch(SketchId(2)), None);
}

#[test]
fn created_documents_are_parts_and_opened_ones_keep_their_kind() {
    let reg = Registered {
        documents: vec![DocId(1), DocId(2), DocId(3)],
        opened: vec![(DocId(2), DocumentKind::Draft), (DocId(3), DocumentKind::Assembly)],
        sketches: Vec::new(),
    };
    assert_eq!(reg.kind(DocId(1)), Some(DocumentKind::Part));
    assert_eq!(reg.kind(DocId(2)), Some(DocumentKind::Draft));
    assert_eq!(reg.kind(DocId(4)), None);
    assert_eq!(reg.check_kind(DocId(1), Needs::Part), Ok(()));
    assert_eq!(reg.check_kind(DocId(3), Needs::Model), Ok(()));
    assert_eq!(reg.check_kind(DocId(4), Needs::Part), Ok(()));
    assert_eq!(
        reg.check_kind(DocId(2), Needs::Model).unwrap_err(),
        "doc-2 is an opened draft document; this tool works only on a part, sheet metal or \
         assembly document. Nothing was sent."
    );
    assert_eq!(
        reg.check_kind(DocId(3), Needs::Part).unwrap_err(),
        "doc-3 is an opened assembly document; this tool works only on a part. Nothing was sent."
    );
}
