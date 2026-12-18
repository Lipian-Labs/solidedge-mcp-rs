// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tolerances of `se_hole` against the scripted double: each tolerance is put on the hole
//! data group by group (that it is on, its type, then its deviations or its class names),
//! after the add (a tapped hole's after its thread size) and before any profile or feature; a
//! fit class is read back with its limits, and one Solid Edge does not know adds no hole and
//! deletes the hole data again; nothing is sent for a hole without tolerances. Sizes are
//! invented.

use se_com::automation::Value;

use super::OFFSET;
use super::fake::{Fake, refused};
use super::hole::{cause, count};
use super::hole_options::{
    counterbore, counterdrill, finite, first, once, one_with, part_for, shape, tapped, through,
};
use super::tapped::unc;
use crate::backend::modeling::hole::{
    ClassName, Deviations, Fit, FitRead, HoleKind, HoleOptions, HoleShape, ThreadDepth, Tolerance,
    ToleranceOf, Tolerances,
};

/// The deviations asked for (metres).
const UPPER: f64 = 0.0001;
const LOWER: f64 = -0.000_05;
/// The limits the scripted hole data gives for a fit class (metres).
const LIMIT_UPPER: f64 = 1.27e-5;
const LIMIT_LOWER: f64 = 0.0;
/// The hole data members of a fit class on the hole's diameter.
const CLASS: &str = "HoleDiameterToleranceHoleClassName";
const CLASS_UPPER: &str = "HoleDiameterToleranceHoleClassUpper";
const CLASS_LOWER: &str = "HoleDiameterToleranceHoleClassLower";
/// What becomes of the hole data of a refused hole.
const STAYS: &str =
    "so no hole was added at this centre; the unused hole data stays in the document";
const DELETED: &str =
    "so no hole was added at this centre; the unused hole data was deleted again";

fn countersink() -> HoleKind {
    HoleKind::Countersink { diameter: OFFSET, angle_deg: 82.0 }
}

/// A tapped hole one inch deep.
fn tapped_blind() -> HoleShape {
    HoleShape::tapped(unc(ThreadDepth::Full), finite(None))
}

/// Options that hold only the deviations [`UPPER`] and [`LOWER`] on the size `of`.
fn unit_on(of: ToleranceOf) -> HoleOptions {
    let (none, some) = (Tolerances::default(), Some(Deviations { upper: UPPER, lower: LOWER }));
    let tolerances = match of {
        ToleranceOf::Diameter => Tolerances { diameter: some.map(Tolerance::Unit), ..none },
        ToleranceOf::Depth => Tolerances { depth: some, ..none },
        ToleranceOf::CounterboreDiameter => Tolerances { counterbore_diameter: some, ..none },
        ToleranceOf::CounterboreDepth => Tolerances { counterbore_depth: some, ..none },
        ToleranceOf::CountersinkDiameter => Tolerances { countersink_diameter: some, ..none },
    };
    HoleOptions { tolerances, ..HoleOptions::default() }
}

/// Options that hold only a fit of the hole class `hole` and, when given, the shaft class
/// `shaft` on the hole's diameter.
fn fitted(hole: &str, shaft: Option<&str>) -> HoleOptions {
    let class = |name: &str| ClassName::parse(name, "fit").unwrap();
    let fit = Fit { hole: class(hole), shaft: shaft.map(class) };
    let tolerances = Tolerances { diameter: Some(Tolerance::Fit(fit)), ..Tolerances::default() };
    HoleOptions { tolerances, ..HoleOptions::default() }
}

/// The four puts of a unit tolerance on the group whose members start with `group`, in order.
fn unit_puts(group: &str) -> [String; 4] {
    [
        format!("put data.Is{group}ToleranceApplied=1"),
        format!("put data.{group}ToleranceType=1"),
        format!("put data.{group}UnitToleranceUpper=0.0001"),
        format!("put data.{group}UnitToleranceLower=-0.00005"),
    ]
}

/// How many log lines name a tolerance member.
fn tolerance_lines(fake: &Fake) -> usize {
    fake.log().iter().filter(|line| line.contains("Tolerance")).count()
}

#[test]
fn a_unit_tolerance_puts_its_four_members_in_order_on_the_group_of_its_size() {
    let added = ("call datas.Add(", "get data.HoleType");
    let threaded = ("put data.ThreadDataByDescription=", "get data.ThreadDescription");
    for (shape, of, group, (before, after)) in [
        (shape(HoleKind::Simple, through()), ToleranceOf::Diameter, "HoleDiameter", added),
        (shape(HoleKind::Simple, finite(None)), ToleranceOf::Depth, "HoleDepth", added),
        (
            shape(counterbore(), finite(None)),
            ToleranceOf::CounterboreDiameter,
            "CounterBoreDiameter",
            added,
        ),
        (
            shape(counterbore(), finite(None)),
            ToleranceOf::CounterboreDepth,
            "CounterBoreDepth",
            added,
        ),
        // A counterdrill's wide part takes its depth from the head clearance.
        (
            shape(counterdrill(), finite(None)),
            ToleranceOf::CounterboreDepth,
            "HeadClearance",
            added,
        ),
        (
            shape(counterdrill(), finite(None)),
            ToleranceOf::CounterboreDiameter,
            "CounterBoreDiameter",
            added,
        ),
        (
            shape(countersink(), through()),
            ToleranceOf::CountersinkDiameter,
            "CounterSinkDiameter",
            added,
        ),
        // A tapped hole's are put after its thread size and before the thread is read back.
        (tapped_blind(), ToleranceOf::Depth, "HoleDepth", threaded),
    ] {
        let fake = part_for(&shape);
        let done = one_with(&fake, shape.clone(), unit_on(of)).unwrap();
        assert_eq!(done.holes.len(), 1, "{shape:?}");
        assert_eq!(done.holes[0].fit, None, "{shape:?}");
        let places: Vec<usize> = unit_puts(group).iter().map(|line| once(&fake, line)).collect();
        assert!(places.is_sorted(), "{group}: {:?}", fake.log());
        let (start, end) = (first(&fake, before), first(&fake, after));
        let hole = first(&fake, "call holes.Add");
        for place in places {
            assert!(start < place && place < end && end < hole, "{group}: {:?}", fake.log());
        }
        // Nothing else is put, and nothing is read back.
        assert_eq!(tolerance_lines(&fake), 4, "{group}: {:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn several_tolerances_are_put_group_by_group_in_the_order_of_their_keys() {
    let deviations = Some(Deviations { upper: UPPER, lower: LOWER });
    let tolerances = Tolerances {
        depth: deviations,
        counterbore_diameter: deviations,
        ..unit_on(ToleranceOf::Diameter).tolerances
    };
    let plain = shape(counterbore(), finite(None));
    let fake = part_for(&plain);
    let options = HoleOptions { tolerances, ..HoleOptions::default() };
    one_with(&fake, plain, options).unwrap();
    let groups = ["HoleDiameter", "HoleDepth", "CounterBoreDiameter"];
    let lines: Vec<String> = groups.iter().flat_map(|group| unit_puts(group)).collect();
    let places: Vec<usize> = lines.iter().map(|line| once(&fake, line)).collect();
    assert!(places.is_sorted(), "{:?}", fake.log());
    assert_eq!(tolerance_lines(&fake), lines.len(), "{:?}", fake.log());
}

#[test]
fn a_fit_puts_its_class_names_and_reads_the_name_and_the_limits_back() {
    let read = |upper, lower| Some(FitRead { upper, lower });
    for (shaft, limits, expected) in [
        (None, true, read(Some(LIMIT_UPPER), Some(LIMIT_LOWER))),
        (Some("g6"), true, read(Some(LIMIT_UPPER), Some(LIMIT_LOWER))),
        // Limits that are not answered do not stop the hole.
        (None, false, read(None, None)),
    ] {
        let plain = shape(HoleKind::Simple, through());
        let mut fake = part_for(&plain);
        if limits {
            fake.val("data", CLASS_UPPER, Value::Float(LIMIT_UPPER));
            fake.val("data", CLASS_LOWER, Value::Float(LIMIT_LOWER));
        }
        let done = one_with(&fake, plain, fitted("H7", shaft)).unwrap();
        assert_eq!(done.holes[0].fit, expected, "{shaft:?}");
        let mut sent = vec![
            "call datas.Add(33,0.00635)",
            "put data.IsHoleDiameterToleranceApplied=1",
            "put data.HoleDiameterToleranceType=0",
            "put data.HoleDiameterToleranceHoleClassName=H7",
        ];
        if shaft.is_some() {
            sent.push("put data.HoleDiameterToleranceShaftClassName=g6");
        }
        sent.extend([
            "get data.HoleDiameterToleranceHoleClassName",
            "get data.HoleDiameterToleranceHoleClassUpper",
            "get data.HoleDiameterToleranceHoleClassLower",
            "get data.HoleType",
            "call holes.AddThroughAll(profile,2,data)",
        ]);
        let places: Vec<usize> = sent.iter().map(|line| once(&fake, line)).collect();
        assert!(places.is_sorted(), "{sent:?}: {:?}", fake.log());
        assert_eq!(tolerance_lines(&fake), sent.len().saturating_sub(3), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_fit_class_that_does_not_read_back_adds_no_hole_and_deletes_the_hole_data() {
    let failed = "deleting the unused hole data did not work, so it stays in the document";
    for (read, deletes, said, fate) in [
        // Measured: an unknown class reads back as an empty name, with no error.
        (Value::Str(String::new()), true, "the class name read back empty", DELETED),
        (Value::Str("H8".to_owned()), true, "the class name read back as another name", DELETED),
        (Value::Empty, true, "the class name read back as no text", DELETED),
        (Value::Str(String::new()), false, "the class name read back empty", failed),
    ] {
        let plain = shape(HoleKind::Simple, through());
        let mut fake = part_for(&plain);
        fake.effect(("data", CLASS), ("data", CLASS), read.clone());
        if deletes {
            fake.val("data", "Delete", Value::Empty);
        } else {
            fake.fail("data", "Delete", refused);
        }
        let cause = cause(one_with(&fake, plain, fitted("ZZ9", None)));
        let starts = "Solid Edge does not know the fit class \"ZZ9\" for a hole diameter of";
        assert!(cause.starts_with(starts) && cause.contains("0.25 in"), "{read:?}: {cause}");
        assert!(cause.contains(said), "{read:?}: {cause}");
        assert!(cause.contains(fate), "{read:?}: {cause}");
        assert!(cause.ends_with("No hole of this call was added"), "{read:?}: {cause}");
        assert_eq!(count(&fake, "call data.Delete"), 1, "{:?}", fake.log());
        // The limits are not asked for, and no profile or feature is made.
        assert_eq!(count(&fake, "get data.HoleDiameterToleranceHoleClassUpper"), 0);
        assert_eq!(count(&fake, "get data.HoleType"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_hole_without_tolerances_sends_none_of_their_members() {
    for plain in [
        shape(HoleKind::Simple, through()),
        shape(counterbore(), finite(Some(118.0))),
        shape(counterdrill(), finite(None)),
        tapped(false),
    ] {
        let fake = part_for(&plain);
        one_with(&fake, plain.clone(), HoleOptions::default()).unwrap();
        assert_eq!(tolerance_lines(&fake), 0, "{plain:?}: {:?}", fake.log());
    }
}

#[test]
fn a_refused_tolerance_put_adds_no_hole_and_says_what_became_of_the_hole_data() {
    let blind = shape(HoleKind::Simple, finite(None));
    for (plain, fate) in [(blind, STAYS), (tapped_blind(), DELETED)] {
        let mut fake = part_for(&plain);
        fake.refuse_put("data", "HoleDepthToleranceType");
        let cause = cause(one_with(&fake, plain.clone(), unit_on(ToleranceOf::Depth)));
        assert!(cause.starts_with("HoleData.HoleDepthToleranceType (put) failed"), "{cause}");
        assert!(cause.contains(fate), "{plain:?}: {cause}");
        let tapped = matches!(plain.kind, HoleKind::Tapped(_));
        assert_eq!(count(&fake, "call data.Delete"), usize::from(tapped), "{:?}", fake.log());
        assert_eq!(count(&fake, "put data.HoleDepthUnitToleranceUpper"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}
