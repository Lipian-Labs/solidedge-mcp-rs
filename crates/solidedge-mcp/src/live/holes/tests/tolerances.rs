// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `tolerances` argument of the hole tool, without Solid Edge: the deviations in metres
//! and the fit classes, each refusal, and the words of the dry run and of the answer.

use std::f64::consts::PI;

use super::options::{counterdrilled, removing, tapped};
use super::*;
use crate::backend::modeling::hole::{
    ClassName, Deviations, Fit, FitRead, HoleOptions, Tolerance, Tolerances,
};

/// What a 6 mm hole 10 mm deep removes from solid material (cubic metres).
const CYLINDER: f64 = PI * 0.003 * 0.003 * 0.01;
/// What every tolerance line ends with.
const STORED: &str = "A tolerance is stored on the hole and does not change the solid.";

/// The deviations `upper` and `lower`, in the call's units.
fn unit(upper: f64, lower: f64) -> Option<ToleranceArg> {
    Some(ToleranceArg { upper: Some(upper), lower: Some(lower), ..ToleranceArg::default() })
}

/// The fit class `fit` with, when given, the shaft class `shaft`.
fn fit(fit: &str, shaft: Option<&str>) -> Option<ToleranceArg> {
    let (fit, shaft) = (Some(fit.to_owned()), shaft.map(str::to_owned));
    Some(ToleranceArg { fit, shaft, ..ToleranceArg::default() })
}

/// Only `arg` on the hole's diameter.
fn on_diameter(arg: Option<ToleranceArg>) -> Option<TolerancesArg> {
    Some(TolerancesArg { diameter: arg, ..TolerancesArg::default() })
}

/// Only `arg` on the hole's depth.
fn on_depth(arg: Option<ToleranceArg>) -> Option<TolerancesArg> {
    Some(TolerancesArg { depth: arg, ..TolerancesArg::default() })
}

/// `upper` and `lower` millimetres as deviations in metres.
fn deviations(upper: f64, lower: f64) -> Deviations {
    let metres = Units::Millimetre.metres();
    Deviations { upper: upper * metres, lower: lower * metres }
}

/// The fit class `name`.
fn class(name: &str) -> ClassName {
    ClassName::parse(name, "fit").unwrap()
}

#[test]
fn the_tolerances_arrive_in_metres_with_their_fit_classes() {
    let none = Tolerances::default();
    let h7 = Fit { hole: class("H7"), shaft: None };
    let recess = TolerancesArg {
        counterbore_diameter: unit(0.1, 0.0),
        counterbore_depth: unit(0.0, -0.1),
        ..TolerancesArg::default()
    };
    for (asked, expected) in [
        (
            HoleArgs { tolerances: on_diameter(unit(0.1, -0.05)), ..args() },
            Tolerances { diameter: Some(Tolerance::Unit(deviations(0.1, -0.05))), ..none },
        ),
        (
            HoleArgs { tolerances: on_diameter(fit(" H7 ", None)), ..args() },
            Tolerances { diameter: Some(Tolerance::Fit(h7)), ..none },
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("H7", Some("g6"))), ..blind() },
            Tolerances {
                diameter: Some(Tolerance::Fit(Fit { shaft: Some(class("g6")), ..h7 })),
                ..none
            },
        ),
        (
            HoleArgs { tolerances: on_depth(unit(0.2, 0.0)), ..blind() },
            Tolerances { depth: Some(deviations(0.2, 0.0)), ..none },
        ),
        (
            HoleArgs { tolerances: on_depth(unit(0.2, -0.2)), ..tapped() },
            Tolerances { depth: Some(deviations(0.2, -0.2)), ..none },
        ),
        (
            HoleArgs { tolerances: Some(recess.clone()), ..counterbored() },
            Tolerances {
                counterbore_diameter: Some(deviations(0.1, 0.0)),
                counterbore_depth: Some(deviations(0.0, -0.1)),
                ..none
            },
        ),
        (
            HoleArgs { tolerances: Some(recess), ..counterdrilled() },
            Tolerances {
                counterbore_diameter: Some(deviations(0.1, 0.0)),
                counterbore_depth: Some(deviations(0.0, -0.1)),
                ..none
            },
        ),
        (
            HoleArgs {
                tolerances: Some(TolerancesArg {
                    countersink_diameter: unit(0.3, -0.3),
                    ..TolerancesArg::default()
                }),
                ..countersunk()
            },
            Tolerances { countersink_diameter: Some(deviations(0.3, -0.3)), ..none },
        ),
        (args(), none),
    ] {
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let expected = HoleOptions { tolerances: expected, ..HoleOptions::default() };
        assert_eq!(spec.options, expected, "{asked:?}");
    }
}

#[test]
fn the_tolerances_are_read_as_the_schema_names_them() {
    let json = "{\"diameter\": {\"fit\": \"H7\", \"shaft\": \"g6\"}, \
                \"depth\": {\"upper\": 0.2, \"lower\": 0}}";
    let read: TolerancesArg = serde_json::from_str(json).unwrap();
    let expected = TolerancesArg {
        diameter: fit("H7", Some("g6")),
        depth: unit(0.2, 0.0),
        ..TolerancesArg::default()
    };
    assert_eq!(read, expected);
    assert_eq!(serde_json::from_str::<TolerancesArg>("{}").ok(), Some(TolerancesArg::default()));
}

#[test]
fn bad_tolerances_are_refused_with_the_key_and_what_to_give() {
    let empty = Some(ToleranceArg::default());
    let mixed = Some(ToleranceArg { upper: Some(0.1), ..fit("H7", None).unwrap_or_default() });
    let half = Some(ToleranceArg { upper: Some(0.1), ..ToleranceArg::default() });
    let shaft = Some(ToleranceArg { shaft: Some("g6".to_owned()), ..ToleranceArg::default() });
    let wide = |arg: Option<ToleranceArg>| {
        Some(TolerancesArg { counterbore_diameter: arg, ..TolerancesArg::default() })
    };
    let deep = |arg: Option<ToleranceArg>| {
        Some(TolerancesArg { counterbore_depth: arg, ..TolerancesArg::default() })
    };
    let sunk = |arg: Option<ToleranceArg>| {
        Some(TolerancesArg { countersink_diameter: arg, ..TolerancesArg::default() })
    };
    let usual = || unit(0.1, -0.05);
    for (bad, expected) in [
        (
            HoleArgs { tolerances: Some(TolerancesArg::default()), ..args() },
            "`tolerances` is empty; give at least one of `diameter`, `depth`, \
             `counterbore_diameter`, `counterbore_depth` and `countersink_diameter`, or leave it \
             out.",
        ),
        (
            HoleArgs { tolerances: on_diameter(empty.clone()), ..args() },
            "`tolerances.diameter` is empty; give `upper` and `lower` (signed deviations in \
             `units`) or a `fit` class, or leave it out.",
        ),
        (
            HoleArgs { tolerances: on_depth(empty), ..blind() },
            "`tolerances.depth` is empty; give `upper` and `lower` (signed deviations in \
             `units`), or leave it out.",
        ),
        (
            HoleArgs { tolerances: on_diameter(mixed.clone()), ..args() },
            "`tolerances.diameter` has `upper` or `lower` together with `fit` or `shaft`; give \
             either two deviations (`upper` and `lower`) or a fit class (`fit`), not both.",
        ),
        (
            HoleArgs { tolerances: on_diameter(half.clone()), ..args() },
            "`tolerances.diameter` needs both `upper` and `lower` (signed deviations in `units`; \
             give 0 for a side without one).",
        ),
        (
            HoleArgs { tolerances: on_depth(half), ..blind() },
            "`tolerances.depth` needs both `upper` and `lower`",
        ),
        (
            HoleArgs { tolerances: on_diameter(shaft), ..args() },
            "`tolerances.diameter.shaft` given without `fit`; give the hole's fit class as `fit` \
             too (e.g. \"H7\"), or leave `shaft` out.",
        ),
        (
            HoleArgs { tolerances: on_depth(fit("H7", None)), ..blind() },
            "`tolerances.depth` has a `fit` or `shaft`; a fit class is for the hole's diameter \
             only (`tolerances.diameter`). Give `upper` and `lower` here.",
        ),
        (
            HoleArgs { tolerances: wide(mixed), ..counterbored() },
            "`tolerances.counterbore_diameter` has a `fit` or `shaft`; a fit class is for the",
        ),
        (
            HoleArgs { tolerances: sunk(fit("H7", Some("g6"))), ..countersunk() },
            "`tolerances.countersink_diameter` has a `fit` or `shaft`",
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("", None)), ..args() },
            "`tolerances.diameter.fit` is empty; give a fit class such as \"H7\", or leave it out.",
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("H7/g6", None)), ..args() },
            "`tolerances.diameter.fit` is \"H7/g6\"; a fit class holds only letters and digits, \
             e.g. \"H7\".",
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("JS13abcdefgh12345", None)), ..args() },
            "`tolerances.diameter.fit` has 17 characters; a fit class has at most 16, e.g. \"H7\".",
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("H7", Some("g 6"))), ..args() },
            "`tolerances.diameter.shaft` is \"g 6\"; a fit class holds only letters and digits",
        ),
        (
            HoleArgs { tolerances: on_diameter(usual()), ..tapped() },
            "`tolerances.diameter` given for a tapped hole, whose diameter comes from its thread",
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("H7", None)), ..tapped() },
            "`tolerances.diameter` given for a tapped hole",
        ),
        (
            HoleArgs { tolerances: on_depth(usual()), ..args() },
            "`tolerances.depth` is for a hole with a `depth`; leave it out, or give `depth` in \
             place of `through_all` or `through_next`.",
        ),
        (
            HoleArgs { tolerances: wide(usual()), ..args() },
            "`tolerances.counterbore_diameter` given for a simple hole; it is for a counterbore \
             or counterdrill hole. Leave it out, or change `kind`.",
        ),
        (
            HoleArgs { tolerances: deep(usual()), ..countersunk() },
            "`tolerances.counterbore_depth` given for a countersink hole; it is for a counterbore",
        ),
        (
            HoleArgs { tolerances: sunk(usual()), ..counterbored() },
            "`tolerances.countersink_diameter` given for a counterbore hole; it is for a \
             countersink hole.",
        ),
        (
            HoleArgs { tolerances: sunk(usual()), ..counterdrilled() },
            "`tolerances.countersink_diameter` given for a counterdrill hole",
        ),
        (
            HoleArgs { tolerances: on_diameter(unit(-0.1, 0.1)), ..args() },
            "`tolerances.diameter.upper` is -0.1, below `lower` (+0.1); give `upper` at or above \
             `lower`.",
        ),
        (
            HoleArgs { tolerances: on_depth(unit(0.0, 0.0)), ..blind() },
            "`tolerances.depth` has `upper` and `lower` both 0, which is no tolerance",
        ),
        (
            HoleArgs { tolerances: on_diameter(unit(6.0, 0.0)), ..args() },
            "`tolerances.diameter.upper` is +6 mm, not smaller than the diameter it belongs to \
             (6 mm); give a deviation smaller than that size.",
        ),
        (
            HoleArgs { tolerances: deep(unit(0.1, -3.0)), ..counterbored() },
            "`tolerances.counterbore_depth.lower` is -3 mm, not smaller than the counterbore \
             depth it belongs to (3 mm)",
        ),
    ] {
        let err = refusal(&bad);
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn a_dry_run_names_each_tolerance_and_says_a_fits_limits_are_read_later() {
    let recess = TolerancesArg {
        counterbore_diameter: unit(0.1, 0.0),
        counterbore_depth: unit(0.0, -0.1),
        ..TolerancesArg::default()
    };
    let both = TolerancesArg {
        diameter: fit("H7", Some("g6")),
        depth: unit(0.2, 0.0),
        ..TolerancesArg::default()
    };
    let inch = HoleArgs { units: UnitsArg::In, ..blind() };
    for (asked, said) in [
        (
            HoleArgs { tolerances: on_diameter(unit(0.1, -0.05)), ..args() },
            vec![
                "no volume is calculated to compare with. Tolerances: diameter +0.1 / -0.05 mm. \
                 A tolerance is stored on the hole and does not change the solid.",
            ],
        ),
        (
            HoleArgs { tolerances: on_diameter(fit("H7", None)), ..blind() },
            vec![
                "Tolerances: diameter H7 (its limits are read when the hole is made). A \
                 tolerance is stored",
                // The calculated volume is that of the plain hole.
                "Calculated: a hole of this shape removes 2.827433e-7 m^3",
            ],
        ),
        (
            HoleArgs { tolerances: Some(both), ..blind() },
            vec![
                "Tolerances: diameter H7 with shaft g6 (its limits are read when the hole is \
                 made); depth +0.2 / 0 mm. A tolerance",
            ],
        ),
        (
            HoleArgs { tolerances: Some(recess), ..counterbored() },
            vec!["Tolerances: counterbore diameter +0.1 / 0 mm; counterbore depth 0 / -0.1 mm. A"],
        ),
        (
            HoleArgs { tolerances: on_depth(unit(0.005, -0.005)), ..inch },
            vec!["Tolerances: depth +0.005 / -0.005 in. A tolerance is stored on the hole"],
        ),
        (
            HoleArgs { tolerances: on_depth(unit(0.2, -0.2)), ..tapped() },
            vec![
                "so no volume is calculated yet. Tolerances: depth +0.2 / -0.2 mm. A tolerance \
                 is stored on the hole and does not change the solid. The size is checked when",
            ],
        ),
    ] {
        let text = hole_dry_run(&prepare_hole(&asked, &reg()).unwrap());
        for expected in said {
            assert!(text.contains(expected), "{expected}: {text}");
        }
        assert!(text.contains(STORED), "{text}");
        assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    }
    let plain = hole_dry_run(&prepare_hole(&blind(), &reg()).unwrap());
    assert!(!plain.contains("olerance"), "{plain}");
}

#[test]
fn the_answer_names_each_tolerance_and_a_fits_limits_as_read_back() {
    let read = |upper, lower| Some(FitRead { upper, lower });
    let h7 = || on_diameter(fit("H7", None));
    for (tolerances, limits, said) in [
        (
            h7(),
            read(Some(1.27e-5), Some(0.0)),
            "Tolerances: diameter H7 (+0.0127 / 0 mm, read back). A tolerance is stored on the \
             hole and does not change the solid.\n",
        ),
        (
            on_diameter(fit("h7", Some("g6"))),
            read(Some(0.0), Some(-1.27e-5)),
            "Tolerances: diameter h7 with shaft g6 (0 / -0.0127 mm, read back). A tolerance",
        ),
        (
            h7(),
            read(Some(1.27e-5), None),
            "Tolerances: diameter H7 (its limits were not answered). A tolerance",
        ),
        (h7(), None, "Tolerances: diameter H7 (its limits were not answered). A tolerance"),
        (
            Some(TolerancesArg {
                diameter: unit(0.1, -0.05),
                depth: unit(0.2, 0.0),
                ..TolerancesArg::default()
            }),
            None,
            "Tolerances: diameter +0.1 / -0.05 mm; depth +0.2 / 0 mm. A tolerance is stored",
        ),
    ] {
        let spec = prepare_hole(&HoleArgs { tolerances, ..blind() }, &reg()).unwrap();
        let mut placed = removing(CYLINDER, None);
        placed.holes[0].fit = limits;
        let text = hole_text(&spec, &placed).unwrap();
        assert!(text.contains(said), "{said}: {text}");
        // A tolerance changes nothing in the calculated volume or in what counts as a miss.
        assert!(text.contains("Calculated: a hole of this shape removes 2.827433e-7 m^3"));
        assert!(!text.contains("only partly met material"), "{text}");
    }
    let plain = prepare_hole(&blind(), &reg()).unwrap();
    let text = hole_text(&plain, &removing(CYLINDER, None)).unwrap();
    assert!(!text.contains("olerance"), "{text}");
}
