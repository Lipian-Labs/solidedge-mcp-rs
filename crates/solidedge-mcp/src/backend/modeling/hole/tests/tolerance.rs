// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tolerances on a hole's sizes (no Solid Edge): which hole takes which tolerance, the
//! deviations and the fit class names, the group of the hole data each goes to, and their
//! words. The values are invented, except the constants Solid Edge takes.

use super::options::{checked, counterdrill, none, tapped};
use super::*;
use crate::backend::modeling::hole::tolerance::{
    MAX_CLASS_NAME, TOLERANCE_APPLIED, TOLERANCE_BY_FIT, TOLERANCE_BY_UNIT, deviation_number,
};

/// Deviations of `upper` and `lower` mm.
fn unit(upper: f64, lower: f64) -> Deviations {
    Deviations { upper: mm(upper), lower: mm(lower) }
}

/// The fit class `name`.
fn class(name: &str) -> ClassName {
    ClassName::parse(name, "tolerances.diameter.fit").unwrap()
}

/// A fit of the hole class `hole` and, when given, the shaft class `shaft`.
fn fit(hole: &str, shaft: Option<&str>) -> Tolerance {
    Tolerance::Fit(Fit { hole: class(hole), shaft: shaft.map(class) })
}

/// Only `deviations` on the size `of`.
fn on(of: ToleranceOf, deviations: Deviations) -> Tolerances {
    let (none, some) = (Tolerances::default(), Some(deviations));
    match of {
        ToleranceOf::Diameter => Tolerances { diameter: some.map(Tolerance::Unit), ..none },
        ToleranceOf::Depth => Tolerances { depth: some, ..none },
        ToleranceOf::CounterboreDiameter => Tolerances { counterbore_diameter: some, ..none },
        ToleranceOf::CounterboreDepth => Tolerances { counterbore_depth: some, ..none },
        ToleranceOf::CountersinkDiameter => Tolerances { countersink_diameter: some, ..none },
    }
}

/// Only `tolerance` on the hole's diameter.
fn on_diameter(tolerance: Tolerance) -> Tolerances {
    Tolerances { diameter: Some(tolerance), ..Tolerances::default() }
}

/// Options that hold `tolerances` only.
fn with(tolerances: Tolerances) -> HoleOptions {
    HoleOptions { tolerances, ..none() }
}

fn through() -> HoleExtent {
    HoleExtent::ThroughAll
}

#[test]
fn the_constants_are_those_solid_edge_takes() {
    assert_eq!((TOLERANCE_APPLIED, TOLERANCE_BY_FIT, TOLERANCE_BY_UNIT), (1, 0, 1));
    assert_eq!(MAX_CLASS_NAME, 16);
}

#[test]
fn good_tolerances_pass() {
    let usual = unit(0.1, -0.05);
    let both = Tolerances {
        counterbore_depth: Some(unit(0.0, -0.1)),
        ..on(ToleranceOf::CounterboreDiameter, unit(0.1, 0.0))
    };
    for (hole, tolerances) in [
        (shape(HoleKind::Simple, through()), on(ToleranceOf::Diameter, usual)),
        (shape(HoleKind::Simple, through()), on(ToleranceOf::Diameter, unit(-0.01, -0.05))),
        (shape(HoleKind::Simple, through()), on(ToleranceOf::Diameter, unit(0.1, 0.1))),
        (shape(HoleKind::Simple, through()), on_diameter(fit("H7", None))),
        (shape(HoleKind::Simple, finite(10.0)), on_diameter(fit("H7", Some("g6")))),
        (shape(HoleKind::Simple, finite(10.0)), on(ToleranceOf::Depth, unit(0.2, 0.0))),
        (shape(counterbore(10.0, 3.0), finite(10.0)), both),
        (shape(counterbore(10.0, 3.0), through()), on(ToleranceOf::Diameter, usual)),
        (shape(counterdrill(11.0, 3.0, 118.0), finite(15.0)), both),
        (shape(counterdrill(11.0, 3.0, 118.0), through()), on_diameter(fit("H8", None))),
        (shape(countersink(12.0, 82.0), through()), on(ToleranceOf::CountersinkDiameter, usual)),
        (shape(countersink(12.0, 82.0), through()), on(ToleranceOf::Diameter, usual)),
        (HoleShape::tapped(unc(ThreadDepth::Full), finite(10.0)), on(ToleranceOf::Depth, usual)),
    ] {
        let result = checked(hole.clone(), with(tolerances));
        assert!(result.is_ok(), "{hole:?} {tolerances:?}: {result:?}");
    }
}

#[test]
fn a_tolerance_on_a_size_the_hole_does_not_have_is_refused() {
    let usual = unit(0.1, -0.05);
    let wide = "it is for a counterbore or counterdrill hole. Leave it out, or change `kind`.";
    for (hole, tolerances, expected) in [
        (
            tapped(false),
            on(ToleranceOf::Diameter, usual),
            "`tolerances.diameter` given for a tapped hole, whose diameter comes from its thread \
             `size`; leave it out.",
        ),
        (
            tapped(false),
            on_diameter(fit("H7", None)),
            "`tolerances.diameter` given for a tapped hole",
        ),
        (
            shape(HoleKind::Simple, through()),
            on(ToleranceOf::Depth, usual),
            "`tolerances.depth` is for a hole with a `depth`; leave it out, or give `depth`",
        ),
        (
            shape(HoleKind::Simple, HoleExtent::ThroughNext),
            on(ToleranceOf::Depth, usual),
            "`tolerances.depth` is for a hole with a `depth`",
        ),
        (
            shape(HoleKind::Simple, through()),
            on(ToleranceOf::CounterboreDiameter, usual),
            "`tolerances.counterbore_diameter` given for a simple hole; it is for a counterbore",
        ),
        (
            shape(countersink(12.0, 82.0), through()),
            on(ToleranceOf::CounterboreDepth, usual),
            "`tolerances.counterbore_depth` given for a countersink hole;",
        ),
        (tapped(false), on(ToleranceOf::CounterboreDepth, usual), wide),
        (
            shape(counterbore(10.0, 3.0), through()),
            on(ToleranceOf::CountersinkDiameter, usual),
            "`tolerances.countersink_diameter` given for a counterbore hole; it is for a \
             countersink hole. Leave it out, or change `kind`.",
        ),
        (
            shape(counterdrill(11.0, 3.0, 118.0), through()),
            on(ToleranceOf::CountersinkDiameter, usual),
            "`tolerances.countersink_diameter` given for a counterdrill hole",
        ),
    ] {
        let err = checked(hole.clone(), with(tolerances)).unwrap_err();
        assert!(err.contains(expected), "{hole:?}: {err} / {expected}");
    }
}

#[test]
fn bad_deviations_are_refused_with_what_was_given() {
    let blind = || shape(HoleKind::Simple, finite(10.0));
    let recessed = || shape(counterbore(10.0, 3.0), finite(10.0));
    for (hole, tolerances, expected) in [
        (
            blind(),
            on(ToleranceOf::Diameter, unit(-0.1, 0.1)),
            "`tolerances.diameter.upper` is -0.1, below `lower` (+0.1); give `upper` at or above \
             `lower`.",
        ),
        (
            blind(),
            on(ToleranceOf::Depth, unit(0.0, 0.0)),
            "`tolerances.depth` has `upper` and `lower` both 0, which is no tolerance; give at \
             least one deviation, or leave it out.",
        ),
        (
            blind(),
            on(ToleranceOf::Diameter, unit(f64::NAN, 0.0)),
            "`tolerances.diameter` has a deviation that is not a number",
        ),
        (
            blind(),
            on(ToleranceOf::Depth, unit(0.1, f64::NEG_INFINITY)),
            "`tolerances.depth` has a deviation that is not a number",
        ),
        (
            blind(),
            on(ToleranceOf::Diameter, unit(6.0, 0.0)),
            "`tolerances.diameter.upper` is +6 mm, not smaller than the diameter it belongs to \
             (6 mm); give a deviation smaller than that size.",
        ),
        (
            blind(),
            on(ToleranceOf::Depth, unit(0.0, -12.0)),
            "`tolerances.depth.lower` is -12 mm, not smaller than the depth it belongs to (10 mm)",
        ),
        (
            recessed(),
            on(ToleranceOf::CounterboreDiameter, unit(10.5, 0.1)),
            "`tolerances.counterbore_diameter.upper` is +10.5 mm, not smaller than the \
             counterbore diameter it belongs to (10 mm)",
        ),
        (
            recessed(),
            on(ToleranceOf::CounterboreDepth, unit(-3.0, -3.5)),
            "`tolerances.counterbore_depth.upper` is -3 mm, not smaller than the counterbore \
             depth it belongs to (3 mm)",
        ),
        (
            shape(countersink(12.0, 82.0), through()),
            on(ToleranceOf::CountersinkDiameter, unit(0.1, -12.0)),
            "`tolerances.countersink_diameter.lower` is -12 mm, not smaller than the countersink \
             diameter it belongs to (12 mm)",
        ),
    ] {
        let err = checked(hole.clone(), with(tolerances)).unwrap_err();
        assert!(err.contains(expected), "{hole:?}: {err} / {expected}");
    }
}

#[test]
fn a_fit_class_name_holds_one_to_sixteen_letters_and_digits() {
    for (text, name) in [("H7", "H7"), (" g6 ", "g6"), ("JS13abcdefgh1234", "JS13abcdefgh1234")] {
        let class = ClassName::parse(text, "tolerances.diameter.fit").unwrap();
        assert_eq!((class.as_str(), class.to_string()), (name, name.to_owned()));
        assert_eq!(format!("{class:?}"), format!("ClassName({name:?})"));
    }
    assert_ne!(class("H7"), class("h7"));
    for (text, expected) in [
        ("", "`tolerances.diameter.shaft` is empty; give a fit class such as \"H7\""),
        ("   ", "`tolerances.diameter.shaft` is empty"),
        (
            "JS13abcdefgh12345",
            "`tolerances.diameter.shaft` has 17 characters; a fit class has at most 16",
        ),
        (
            "H 7",
            "`tolerances.diameter.shaft` is \"H 7\"; a fit class holds only letters and digits",
        ),
        ("H7/g6", "`tolerances.diameter.shaft` is \"H7/g6\"; a fit class holds only letters"),
        ("\u{e9}7", "a fit class holds only letters and digits, e.g. \"H7\"."),
    ] {
        let err = ClassName::parse(text, "tolerances.diameter.shaft").unwrap_err();
        assert!(err.contains(expected), "{text:?}: {err} / {expected}");
    }
}

#[test]
fn each_tolerance_has_its_key_its_words_and_its_group_of_the_hole_data() {
    let bore = counterbore(10.0, 3.0);
    let drill = counterdrill(11.0, 3.0, 118.0);
    for (of, key, words, kind, group) in [
        (ToleranceOf::Diameter, "diameter", "diameter", &bore, ToleranceGroup::HoleDiameter),
        (ToleranceOf::Depth, "depth", "depth", &drill, ToleranceGroup::HoleDepth),
        (
            ToleranceOf::CounterboreDiameter,
            "counterbore_diameter",
            "counterbore diameter",
            &drill,
            ToleranceGroup::CounterBoreDiameter,
        ),
        (
            ToleranceOf::CounterboreDepth,
            "counterbore_depth",
            "counterbore depth",
            &bore,
            ToleranceGroup::CounterBoreDepth,
        ),
        // A counterdrill's wide part takes its depth from the head clearance.
        (
            ToleranceOf::CounterboreDepth,
            "counterbore_depth",
            "counterbore depth",
            &drill,
            ToleranceGroup::HeadClearance,
        ),
        (
            ToleranceOf::CountersinkDiameter,
            "countersink_diameter",
            "countersink diameter",
            &countersink(12.0, 82.0),
            ToleranceGroup::CounterSinkDiameter,
        ),
    ] {
        assert_eq!((of.key(), of.words(), of.group(kind)), (key, words, group), "{of:?}");
    }
}

#[test]
fn the_tolerances_are_listed_in_the_order_of_their_keys() {
    let none = Tolerances::default();
    assert!(none.is_empty());
    assert_eq!((none.given().count(), none.fit()), (0, None));
    let all = Tolerances {
        diameter: Some(fit("H7", Some("g6"))),
        depth: Some(unit(0.2, 0.0)),
        counterbore_diameter: Some(unit(0.1, 0.0)),
        counterbore_depth: Some(unit(0.0, -0.1)),
        countersink_diameter: Some(unit(0.3, -0.3)),
    };
    assert!(!all.is_empty());
    let keys: Vec<&str> = all.given().map(|(of, _)| of.key()).collect();
    let expected =
        ["diameter", "depth", "counterbore_diameter", "counterbore_depth", "countersink_diameter"];
    assert_eq!(keys, expected);
    assert_eq!(all.fit(), Some(Fit { hole: class("H7"), shaft: Some(class("g6")) }));
    assert_eq!(on(ToleranceOf::Diameter, unit(0.1, 0.0)).fit(), None);
    let deep = on(ToleranceOf::Depth, unit(0.2, 0.0));
    let listed: Vec<(ToleranceOf, Tolerance)> = deep.given().collect();
    assert_eq!(listed, [(ToleranceOf::Depth, Tolerance::Unit(unit(0.2, 0.0)))]);
}

#[test]
fn deviations_are_written_signed_in_the_units_of_the_call() {
    for (metres, units, expected) in [
        (0.0001, Units::Millimetre, "+0.1"),
        (-0.000_05, Units::Millimetre, "-0.05"),
        (0.0, Units::Millimetre, "0"),
        (-0.0, Units::Millimetre, "0"),
        (1.27e-5, Units::Millimetre, "+0.0127"),
        (0.01, Units::Millimetre, "+10"),
        (-0.000_025_4, Units::Inch, "-0.001"),
        // Below the sixth decimal a deviation is written as zero.
        (1.0e-12, Units::Millimetre, "0"),
    ] {
        assert_eq!(deviation_number(metres, units), expected, "{metres} {units:?}");
    }
    assert_eq!(unit(0.1, -0.05).words(Units::Millimetre), "+0.1 / -0.05 mm");
    assert_eq!(unit(0.0127, 0.0).words(Units::Millimetre), "+0.0127 / 0 mm");
    let inch = Deviations { upper: 0.0, lower: -0.000_025_4 };
    assert_eq!(inch.words(Units::Inch), "0 / -0.001 in");
}

#[test]
fn the_limits_of_a_fit_are_known_only_when_both_were_answered() {
    let both = FitRead { upper: Some(1.27e-5), lower: Some(0.0) };
    assert_eq!(both.limits(), Some(Deviations { upper: 1.27e-5, lower: 0.0 }));
    assert_eq!(FitRead { upper: None, ..both }.limits(), None);
    assert_eq!(FitRead { lower: None, ..both }.limits(), None);
}

#[test]
fn a_tolerance_changes_nothing_in_the_calculated_volume() {
    let hole = shape(counterbore(10.0, 3.0), finite(10.0));
    let tolerances = Tolerances {
        diameter: Some(fit("H7", None)),
        ..on(ToleranceOf::CounterboreDepth, unit(0.1, -0.1))
    };
    assert_eq!(with(tolerances).volume(&hole), none().volume(&hole));
    assert_eq!(none().volume(&hole), hole.volume());
}
