// SPDX-License-Identifier: MIT OR Apache-2.0
//! The checks of `se_variable_set` and of dimension names, and how the closure rule treats a
//! named line (no Solid Edge). Every name is invented.

use super::*;
use crate::backend::constraints::plan;
use crate::backend::modeling::Point;

fn line(a: (f64, f64), b: (f64, f64)) -> Element {
    Element::Line { start: Point { x: a.0, y: a.1 }, end: Point { x: b.0, y: b.1 } }
}

/// A 40 x 20 mm rectangle from (10, 10) mm: lines 1 and 3 horizontal, 2 and 4 vertical.
fn rectangle() -> SketchSpec {
    let lines = vec![
        line((0.01, 0.01), (0.05, 0.01)),
        line((0.05, 0.01), (0.05, 0.03)),
        line((0.05, 0.03), (0.01, 0.03)),
        line((0.01, 0.03), (0.01, 0.01)),
    ];
    SketchSpec::new(DocId(1), 1, lines, None).unwrap()
}

fn length(element: usize, name: &str) -> DimensionName {
    DimensionName { element, kind: NameKind::Length, name: name.to_owned(), formula: None }
}

fn lengths(spec: &SketchSpec) -> Vec<usize> {
    plan(spec)
        .dimensions
        .iter()
        .filter_map(|d| match d {
            Dimension::Length(Ref::Element(i)) => Some(*i),
            _ => None,
        })
        .collect()
}

#[test]
fn a_change_takes_a_checked_name_and_formula() {
    let spec = VariableSetSpec::new(DocId(1), " Width ", Change::Formula("2 in".into())).unwrap();
    assert_eq!(spec.name, "Width");
    assert_eq!(spec.change.text(), "2 in");
    let bad = VariableSetSpec::new(DocId(1), "2Width", Change::Formula("1".into()));
    assert!(bad.unwrap_err().contains("must start with a letter"));
    let link = VariableSetSpec::new(DocId(1), "Width", Change::Formula("@'a.par'!W".into()));
    assert!(link.unwrap_err().contains("not supported yet"));
    let own = VariableSetSpec::new(DocId(1), "Width", Change::Formula("WIDTH + 1 in".into()));
    assert!(own.unwrap_err().contains("uses Width itself"));
}

#[test]
fn values_are_sent_as_text_with_their_unit_and_checked_for_range() {
    let text = |value, units| Change::Value { value, units }.text();
    assert_eq!(text(3.0, ValueUnits::Inch), "3 in");
    assert_eq!(text(12.5, ValueUnits::Millimetre), "12.5 mm");
    assert_eq!(text(-30.0, ValueUnits::Degree), "-30 deg");
    assert_eq!(text(4.0, ValueUnits::Scalar), "4");
    let new = |value, units| VariableSetSpec::new(DocId(1), "W", Change::Value { value, units });
    assert!(new(3.0, ValueUnits::Inch).is_ok());
    assert!(new(0.0, ValueUnits::Millimetre).is_ok());
    assert!(new(5000.0, ValueUnits::Inch).unwrap_err().contains("at most 100 m"));
    assert!(new(f64::NAN, ValueUnits::Scalar).is_err());
    assert!(new(f64::INFINITY, ValueUnits::Degree).is_err());
    assert!(new(361.0, ValueUnits::Degree).unwrap_err().contains("360 degrees"));
}

#[test]
fn units_suit_their_units_types() {
    assert!(ValueUnits::Inch.fits(UNITS_DISTANCE) && ValueUnits::Millimetre.fits(UNITS_DISTANCE));
    assert!(!ValueUnits::Inch.fits(UNITS_ANGLE));
    assert!(ValueUnits::Degree.fits(UNITS_ANGLE) && !ValueUnits::Degree.fits(UNITS_DISTANCE));
    assert!(ValueUnits::Scalar.fits(58) && !ValueUnits::Scalar.fits(UNITS_DISTANCE));
    assert_eq!(ValueUnits::wanted(UNITS_ANGLE), "\"deg\"");
}

#[test]
fn a_scan_is_partial_when_it_missed_entries_or_dimensions() {
    let scan = |read, total, dimensions| Scan { read, total, dimensions };
    assert!(!scan(5, Some(5), true).partial());
    assert!(scan(4, Some(5), true).partial());
    assert!(scan(5, Some(5), false).partial());
    assert!(scan(0, None, true).partial());
}

#[test]
fn names_must_fit_their_elements_and_be_given_once() {
    let ok = rectangle().with_names(vec![length(0, "Width"), length(1, "Height")]).unwrap();
    assert_eq!(ok.names.len(), 2);
    let cases = [
        (vec![length(4, "Width")], "is not an element of this sketch (1 to 4)"),
        (
            vec![DimensionName { kind: NameKind::Diameter, ..length(0, "Width") }],
            "element 1 is a line; a diameter belongs to a circle",
        ),
        (vec![length(0, "1st")], "must start with a letter"),
        (vec![length(0, "Width"), length(0, "Other")], "length of element 1 is named twice"),
        (vec![length(0, "Width"), length(1, "WIDTH")], "the name WIDTH is given twice"),
        (
            vec![DimensionName { formula: Some("Width*2".into()), ..length(0, "Width") }],
            "uses Width itself",
        ),
        (
            vec![DimensionName { formula: Some("'b.par'!X".into()), ..length(0, "Width") }],
            "not supported yet",
        ),
    ];
    for (names, expected) in cases {
        let err = rectangle().with_names(names).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn a_named_line_keeps_its_length_and_another_of_its_class_is_skipped() {
    // Unnamed, the closure skips the last line of each class: 3 and 4 get no length.
    assert_eq!(lengths(&rectangle()), [0, 1]);
    let named = rectangle().with_names(vec![length(2, "Width")]).unwrap();
    assert_eq!(lengths(&named), [1, 2]);
    let plan = plan(&named);
    assert_eq!(unplanned(&named, &plan, &named.names[0]), None);
}

#[test]
fn when_every_line_of_a_class_is_named_one_of_them_is_not_named() {
    let named = rectangle().with_names(vec![length(0, "Top"), length(2, "Bottom")]).unwrap();
    assert_eq!(lengths(&named), [0, 1]);
    let plan = plan(&named);
    assert_eq!(unplanned(&named, &plan, &named.names[0]), None);
    let why = unplanned(&named, &plan, &named.names[1]).unwrap();
    assert!(why.contains("fixed by its loop's closure"), "{why}");
}

#[test]
fn the_second_of_an_equal_pair_is_not_named() {
    let circle = |x| Element::Circle { centre: Point { x, y: 0.02 }, radius: 0.005 };
    let spec = SketchSpec::new(DocId(1), 1, vec![circle(0.02), circle(0.05)], None).unwrap();
    let diameter = DimensionName { kind: NameKind::Diameter, ..length(1, "Bore") };
    let named = spec.with_equal(&[[1, 2]]).unwrap().with_names(vec![diameter]).unwrap();
    let plan = plan(&named);
    let why = unplanned(&named, &plan, &named.names[0]).unwrap();
    assert_eq!(why, "element 2 is equal to element 1, which carries the size");
}

#[test]
fn a_name_matches_only_its_own_dimension() {
    let name = DimensionName { kind: NameKind::Radius, ..length(2, "R") };
    assert_eq!(name.label(), "radius of element 3");
    assert!(name.names(&Dimension::Radius(Ref::Element(2))));
    assert!(!name.names(&Dimension::Radius(Ref::Element(1))));
    assert!(!name.names(&Dimension::Length(Ref::Element(2))));
    assert!(!name.names(&Dimension::Radius(Ref::Axis)));
    assert_eq!(Dimension::Radius(Ref::Element(2)).label(), name.label());
}

#[test]
fn a_formula_that_changed_the_size_is_noticed() {
    let named = |drawn, value| Named { drawn, value, formula_refused: None };
    assert!(named(Some(0.05), Some(0.0762)).resized());
    assert!(!named(Some(0.05), Some(0.050_000_1)).resized());
    assert!(!named(None, Some(0.0762)).resized());
}
