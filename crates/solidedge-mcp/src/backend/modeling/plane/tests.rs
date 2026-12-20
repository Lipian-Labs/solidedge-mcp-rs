// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the plane data and its checks. Every name and number is invented, except the
//! constants the code under test sends or compares.

use super::*;

/// The status number of an OK feature.
const STATUS_OK: i64 = 1_216_476_310;
/// The status number of a failed feature.
const STATUS_FAILED: i64 = 1_216_476_311;

const DOC: DocId = DocId(1);

/// plane-1 (parallel to base plane 1) and plane-2 (parallel to base plane 3) of doc-1,
/// plane-3 of doc-2, and plane-4 of doc-1, an angled plane.
fn planes() -> Vec<MadePlane> {
    vec![
        MadePlane { id: PlaneId(1), document: DOC, base: Some(1) },
        MadePlane { id: PlaneId(2), document: DOC, base: Some(3) },
        MadePlane { id: PlaneId(3), document: DocId(2), base: Some(2) },
        MadePlane { id: PlaneId(4), document: DOC, base: None },
    ]
}

fn site() -> PlaneSite {
    PlaneSite::of_base(1).unwrap()
}

fn done(status: Option<i64>, global: Option<bool>) -> PlaneDone {
    PlaneDone {
        id: None,
        made_name: None,
        name: None,
        name_refused: None,
        status,
        global,
        count_before: None,
        count_after: None,
        removal: None,
        normal: None,
    }
}

#[test]
fn plane_ids_print_and_parse_like_the_other_ids() {
    assert_eq!(PlaneId(12).to_string(), "plane-12");
    assert_eq!(PlaneId::parse("plane-12"), Some(PlaneId(12)));
    assert_eq!(PlaneId::parse(" plane-3 "), Some(PlaneId(3)));
    for bad in ["", "plane-", "plane-x", "sketch-1", "3", "plane-1234567890"] {
        assert_eq!(PlaneId::parse(bad), None, "{bad}");
    }
}

#[test]
fn a_base_plane_is_one_to_three() {
    for number in 1..=3 {
        let site = PlaneSite::of_base(number).unwrap();
        assert_eq!((site.parent, site.base), (PlaneParent::Base(number), Some(number)));
    }
    for number in [0, 4, 255] {
        assert_eq!(PlaneSite::of_base(number), None, "{number}");
    }
}

#[test]
fn a_made_plane_gives_its_base_and_must_be_known_and_of_the_document() {
    let site = PlaneSite::made(PlaneId(2), DOC, &planes()).unwrap();
    assert_eq!((site.parent, site.base), (PlaneParent::Made(PlaneId(2)), Some(3)));
    let angled = PlaneSite::made(PlaneId(4), DOC, &planes()).unwrap();
    assert_eq!((angled.parent, angled.base), (PlaneParent::Made(PlaneId(4)), None));
    assert_eq!(
        PlaneSite::made(PlaneId(9), DOC, &planes()).unwrap_err(),
        "No plane plane-9 was made in this session (known: plane-1, plane-2, plane-3, plane-4)."
    );
    assert_eq!(
        PlaneSite::made(PlaneId(1), DOC, &[]).unwrap_err(),
        "No plane plane-1 was made in this session (known: none)."
    );
    assert_eq!(
        PlaneSite::made(PlaneId(3), DOC, &planes()).unwrap_err(),
        "Plane plane-3 belongs to doc-2, not doc-1."
    );
}

#[test]
fn the_sign_of_the_offset_picks_the_side_and_the_distance_is_sent_without_it() {
    let cases = [
        (50.0, Units::Millimetre, NORMAL_SIDE, "right", 0.05),
        (-50.0, Units::Millimetre, REVERSE_NORMAL_SIDE, "left", 0.05),
        (2.0, Units::Inch, NORMAL_SIDE, "right", 0.0508),
        (-0.5, Units::Inch, REVERSE_NORMAL_SIDE, "left", 0.0127),
    ];
    for (offset, units, side, word, distance) in cases {
        let spec = PlaneSpec::new(DOC, site(), (offset, units)).unwrap();
        assert_eq!((spec.side(), spec.side_word()), (side, word), "{offset}");
        assert!((spec.amount() - distance).abs() < 1e-12, "{offset}: {}", spec.amount());
        let PlanePlacement::Offset { metres, units: given } = spec.place else {
            panic!("{spec:?}")
        };
        assert_eq!(metres.is_sign_positive(), offset > 0.0, "{offset}");
        assert_eq!((spec.from, spec.base, given), (PlaneParent::Base(1), Some(1), units));
        assert!(!spec.is_angled());
    }
}

#[test]
fn a_plane_parallel_to_an_angled_plane_is_parallel_to_no_base_plane() {
    let site = PlaneSite::made(PlaneId(4), DOC, &planes()).unwrap();
    let spec = PlaneSpec::new(DOC, site, (5.0, Units::Millimetre)).unwrap();
    assert_eq!((spec.from, spec.base), (PlaneParent::Made(PlaneId(4)), None));
}

#[test]
fn an_offset_that_is_zero_not_a_number_or_huge_is_refused() {
    let cases = [
        (0.0, Units::Millimetre),
        (-0.0, Units::Inch),
        (0.000_5, Units::Millimetre),
        (f64::NAN, Units::Millimetre),
        (f64::INFINITY, Units::Inch),
        (f64::NEG_INFINITY, Units::Inch),
        (100_001.0, Units::Millimetre),
        (-4000.0, Units::Inch),
    ];
    for (offset, units) in cases {
        let err = PlaneSpec::new(DOC, site(), (offset, units)).unwrap_err();
        assert!(err.starts_with("`offset` is "), "{offset}: {err}");
        assert!(err.contains("give a distance that is not zero, at most 100 m"), "{err}");
    }
    // The limits themselves: just above the tolerance, and the largest length taken.
    assert!(PlaneSpec::new(DOC, site(), (0.002, Units::Millimetre)).is_ok());
    assert!(PlaneSpec::new(DOC, site(), (-99_999.0, Units::Millimetre)).is_ok());
}

#[test]
fn a_name_is_trimmed_and_checked() {
    let spec = || PlaneSpec::new(DOC, site(), (50.0, Units::Millimetre)).unwrap();
    assert_eq!(spec().named(None).unwrap().name, None);
    assert_eq!(spec().named(Some("  Top of post ")).unwrap().name.as_deref(), Some("Top of post"));
    let longest = "n".repeat(MAX_PLANE_NAME_CHARS);
    assert_eq!(spec().named(Some(&longest)).unwrap().name, Some(longest.clone()));
    let too_long = format!("{longest}n");
    for bad in ["", "   ", "Top\nof post", "Top\u{7}", too_long.as_str()] {
        let err = spec().named(Some(bad)).unwrap_err();
        assert!(err.starts_with("`name` must be 1 to 64 characters"), "{bad:?}: {err}");
    }
}

#[test]
fn only_a_global_plane_with_an_ok_status_reads_good() {
    let cases = [
        (Some(STATUS_OK), Some(true), true),
        (Some(STATUS_OK), Some(false), false),
        (Some(STATUS_OK), None, false),
        (Some(STATUS_FAILED), Some(true), false),
        (Some(0), Some(true), false),
        (None, Some(true), false),
        (None, None, false),
    ];
    for (status, global, good) in cases {
        assert_eq!(done(status, global).reads_good(), good, "{status:?} {global:?}");
    }
}

#[test]
fn a_sketch_names_its_base_plane_or_its_made_plane() {
    let circle = Element::Circle { centre: Point { x: 0.0, y: 0.0 }, radius: 0.01 };
    let spec = SketchSpec::new(DOC, 3, vec![circle], None).unwrap();
    assert_eq!((spec.on, spec.plane_words().as_str()), (None, "reference plane 3"));
    let on_made = spec.on_made(PlaneId(2));
    assert_eq!((on_made.plane, on_made.on), (Some(3), Some(PlaneId(2))));
    assert_eq!(on_made.plane_words(), "plane-2 (parallel to reference plane 3)");
    let angled = SketchSpec::on_angled(DOC, PlaneId(4), (vec![circle], None)).unwrap();
    assert_eq!((angled.plane, angled.on), (None, Some(PlaneId(4))));
    assert_eq!(angled.plane_words(), "plane-4 (an angled plane)");
}

#[test]
fn a_sketch_on_an_angled_plane_checks_its_geometry_as_any_other() {
    let point = Point { x: 0.0, y: 0.0 };
    let degenerate = Element::Line { start: point, end: point };
    let err = SketchSpec::on_angled(DOC, PlaneId(4), (vec![degenerate], None)).unwrap_err();
    let on_base = SketchSpec::new(DOC, 1, vec![degenerate], None).unwrap_err();
    assert_eq!(err, on_base);
}

#[test]
fn a_sketch_on_an_angled_plane_plans_nothing_to_the_base_axes_and_says_so() {
    use crate::backend::constraints::{Dimension, Ref, plan};
    let circle = Element::Circle { centre: Point { x: 0.02, y: 0.0 }, radius: 0.005 };
    let on_base = SketchSpec::new(DOC, 1, vec![circle], None).unwrap();
    assert!(plan(&on_base).needs_base());
    let angled = SketchSpec::on_angled(DOC, PlaneId(4), (vec![circle], None)).unwrap();
    let planned = plan(&angled);
    assert!(!planned.needs_base(), "{planned:?}");
    assert!(planned.relations.is_empty(), "{planned:?}");
    assert_eq!(planned.dimensions, [Dimension::Diameter(Ref::Element(0))]);
    let why = "not added: the plane is angled, and its base axes are not known";
    assert_eq!(
        planned.free,
        [
            format!("point on: element 1 centre on the base x axis ({why})"),
            format!("distance of element 1 from the base y axis ({why})"),
        ]
    );
}

mod angled;

#[test]
fn a_parent_reads_as_the_texts_name_it() {
    assert_eq!(PlaneParent::Base(2).to_string(), "reference plane 2");
    assert_eq!(PlaneParent::Made(PlaneId(4)).to_string(), "plane-4");
}
