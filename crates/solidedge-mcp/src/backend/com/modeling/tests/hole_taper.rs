// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tapered holes against the scripted double: a regular hole's data gets the treatment, the
//! method, the taper and the end the diameter is at, in that order, after the add (and a V
//! bottom) and before the options, any profile or feature; all four are read back, and a
//! difference or a refused put adds no hole; nothing of it is sent for any other kind. Sizes
//! are invented.

use se_com::automation::Value;

use super::fake::Fake;
use super::hole::{cause, count, drilled, one};
use super::hole_options::{finite, first, once, one_with, part_for, shape};
use crate::backend::modeling::hole::{
    Deviations, DiameterAt, HoleKind, HoleOptions, HoleShape, Taper, TaperBy, Tolerances,
};

/// The hole data members of a taper, in the order they are put.
const MEMBERS: [&str; 4] = ["TreatmentType", "TaperMethod", "Taper", "TaperDimType"];
/// What becomes of the hole data of a refused hole.
const STAYS: &str =
    "so no hole was added at this centre; the unused hole data stays in the document";

/// A hole one inch deep, a quarter inch wide at `diameter_at`, whose wall leans by `by`.
fn tapered(by: TaperBy, diameter_at: DiameterAt) -> HoleShape {
    shape(HoleKind::Tapered(Taper { by, diameter_at }), finite(None))
}

/// [`tapered`] by 5 degrees with the diameter at the bottom.
fn usual() -> HoleShape {
    tapered(TaperBy::Angle(5.0), DiameterAt::Bottom)
}

/// The puts on the hole data, in order.
fn puts(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|line| line.starts_with("put data.")).collect()
}

#[test]
fn the_taper_is_put_in_order_and_read_back_before_the_profile_and_the_hole() {
    for (by, diameter_at, sent) in [
        (TaperBy::Angle(5.0), DiameterAt::Bottom, ["=38", "=45", "=5", "=148"]),
        (TaperBy::Angle(5.0), DiameterAt::Top, ["=38", "=45", "=5", "=147"]),
        (TaperBy::Ratio(0.1), DiameterAt::Bottom, ["=38", "=46", "=0.1", "=148"]),
        (TaperBy::Ratio(0.1), DiameterAt::Top, ["=38", "=46", "=0.1", "=147"]),
    ] {
        let hole = tapered(by, diameter_at);
        let fake = drilled(&hole);
        let done = one(&fake, hole.clone()).unwrap();
        assert_eq!(done.holes.len(), 1, "{hole:?}");
        let expected: Vec<String> = MEMBERS
            .iter()
            .zip(sent)
            .map(|(member, value)| format!("put data.{member}{value}"))
            .collect();
        assert_eq!(puts(&fake), expected, "{:?}", fake.log());
        let added = once(&fake, "call datas.Add(33,0.00635)");
        let last_put = once(&fake, &format!("put data.TaperDimType{}", sent[3]));
        let profile = first(&fake, "call sets.Add");
        let made = once(&fake, "call holes.AddFinite(profile,2,0.0254,data)");
        assert!(added < last_put && last_put < profile && profile < made, "{:?}", fake.log());
        for member in MEMBERS {
            let read = once(&fake, &format!("get data.{member}"));
            assert!(last_put < read && read < profile, "{member}: {:?}", fake.log());
        }
        assert_eq!(count(&fake, "get data.HoleDiameter"), 1, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_v_bottom_comes_before_the_taper_and_a_depth_tolerance_after_it() {
    let pointed = HoleShape { extent: finite(Some(118.0)), ..usual() };
    let deviations = Deviations { upper: 0.0001, lower: -0.000_05 };
    let tolerances = Tolerances { depth: Some(deviations), ..Tolerances::default() };
    let options = HoleOptions { tolerances, ..HoleOptions::default() };
    let fake = part_for(&pointed);
    one_with(&fake, pointed, options).unwrap();
    let places: Vec<usize> = [
        "call datas.Add(33,0.00635)",
        "put data.BottomAngle=118",
        "put data.TreatmentType=38",
        "put data.TaperDimType=148",
        "put data.IsHoleDepthToleranceApplied=1",
        "get data.HoleType",
        "get data.Taper",
        "get data.BottomAngle",
        "call sets.Add",
    ]
    .iter()
    .map(|line| once(&fake, line))
    .collect();
    assert!(places.is_sorted(), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_taper_that_reads_back_differently_is_an_error_before_any_profile_or_feature() {
    for (member, answer, said) in [
        ("TreatmentType", Value::Int(37), "TreatmentType is 37, asked 38"),
        ("TreatmentType", Value::Empty, "TreatmentType is not answered, asked 38"),
        ("TaperMethod", Value::Int(46), "TaperMethod is 46, asked 45"),
        ("Taper", Value::Float(4.0), "Taper is 4, asked 5"),
        ("TaperDimType", Value::Int(147), "TaperDimType is 147, asked 148"),
    ] {
        let mut fake = drilled(&usual());
        // What the last put leaves behind in place of what was put.
        fake.effect(("data", "TaperDimType"), ("data", member), answer);
        let cause = cause(one(&fake, usual()));
        assert!(cause.contains(said), "{cause}");
        assert!(cause.contains(STAYS), "{cause}");
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_refused_put_adds_no_hole_and_the_hole_data_stays() {
    for member in MEMBERS {
        let mut fake = drilled(&usual());
        fake.refuse_put("data", member);
        let cause = cause(one(&fake, usual()));
        assert!(cause.starts_with(&format!("HoleData.{member} (put) failed")), "{cause}");
        assert!(cause.contains(STAYS), "{member}: {cause}");
        assert!(cause.ends_with("No hole of this call was added"), "{member}: {cause}");
        assert_eq!(count(&fake, "call data.Delete"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_hole_that_is_not_tapered_sends_and_reads_nothing_of_a_taper() {
    let plain = shape(HoleKind::Simple, finite(None));
    let fake = drilled(&plain);
    one(&fake, plain).unwrap();
    for member in MEMBERS {
        for line in [format!("put data.{member}"), format!("get data.{member}")] {
            assert_eq!(count(&fake, &line), 0, "{line}: {:?}", fake.log());
        }
    }
}
