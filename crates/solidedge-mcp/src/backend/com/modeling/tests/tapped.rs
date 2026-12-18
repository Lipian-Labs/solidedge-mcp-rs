// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tapped holes against the scripted double: the hole data's thread put in order and read
//! back before any profile or feature, and refused (the hole data deleted again) when Solid
//! Edge gives another thread or none. The standard is invented.

use se_com::automation::Value;

use super::fake::{Fake, refused};
use super::hole::{OFF_AXES, cause, count, drilled, one, parted, place, spec};
use super::{DIAMETER, IN};
use crate::backend::modeling::hole::thread::TAPPED_ADD_DIAMETER_M;
use crate::backend::modeling::hole::{
    HoleExtent, HoleKind, HoleShape, Thread, ThreadDepth, ThreadRead,
};

/// The size asked for, and what the scripted thread table gives for it (metres).
const SIZE: &str = "1/4-20 UNC";
const NOMINAL: f64 = 0.00635;
const TAP_DRILL: f64 = 0.005_105_4;
const MINOR: f64 = 0.004_975_9;
/// The puts every tapped hole starts with, in order.
const FIRST_PUTS: [&str; 4] = [
    "put data.Standard=Test Inch",
    "put data.SubType=Standard Thread",
    "put data.TreatmentType=37",
    "put data.ThreadDataByDescription=1/4-20 UNC",
];

/// A right-hand thread of [`SIZE`] from the invented hole database "Test Inch".
fn unc(depth: ThreadDepth) -> Thread {
    let (standard, size) = ("Test Inch".to_owned(), SIZE.to_owned());
    Thread { standard, size, depth, left_handed: false }
}

fn through() -> HoleExtent {
    HoleExtent::ThroughAll
}

fn finite() -> HoleExtent {
    HoleExtent::Finite { depth: IN, bottom_angle_deg: None }
}

/// A part whose holes come out OK and whose hole data reads back the thread `described`,
/// with the diameters of [`SIZE`].
fn threaded(described: &str) -> Fake {
    let simple = HoleShape { diameter: DIAMETER, kind: HoleKind::Simple, extent: through() };
    let mut f = drilled(&simple);
    f.val("data", "ThreadDescription", Value::Str(described.to_owned()));
    f.val("data", "ThreadNominalDiameter", Value::Float(NOMINAL));
    f.val("data", "ThreadTapDrillDiameter", Value::Float(TAP_DRILL));
    f.val("data", "ThreadMinorDiameter", Value::Float(MINOR));
    f.val("data", "Delete", Value::Empty);
    f
}

/// The puts on the hole data, in order.
fn puts(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|line| line.starts_with("put data.")).collect()
}

/// A log line's position, panicking with the log when it is missing.
fn at(fake: &Fake, line: &str) -> usize {
    let log = fake.log();
    log.iter().position(|l| l.starts_with(line)).unwrap_or_else(|| panic!("{line}: {log:?}"))
}

#[test]
fn the_thread_is_put_in_order_and_read_back_before_the_profile_and_the_hole() {
    let mut left = unc(ThreadDepth::Full);
    left.left_handed = true;
    for (thread, extent, rest, sent) in [
        (
            unc(ThreadDepth::Full),
            through(),
            vec!["put data.ThreadDepthMethod=16", "put data.IsThreadLeftHanded=false"],
            "call holes.AddThroughAll(profile,2,data)",
        ),
        (
            unc(ThreadDepth::Finite(0.5 * IN)),
            finite(),
            vec![
                "put data.ThreadDepthMethod=13",
                "put data.ThreadDepth=0.0127",
                "put data.IsThreadLeftHanded=false",
            ],
            "call holes.AddFinite(profile,2,0.0254,data)",
        ),
        (
            left,
            finite(),
            vec!["put data.ThreadDepthMethod=44", "put data.IsThreadLeftHanded=true"],
            "call holes.AddFinite(profile,2,0.0254,data)",
        ),
    ] {
        let fake = threaded(SIZE);
        let done = one(&fake, HoleShape::tapped(thread, extent)).unwrap();
        let expected: Vec<&str> = FIRST_PUTS.iter().copied().chain(rest).collect();
        assert_eq!(puts(&fake), expected, "{:?}", fake.log());
        let added = at(&fake, &format!("call datas.Add(33,{TAPPED_ADD_DIAMETER_M})"));
        let read = at(&fake, "get data.ThreadMinorDiameter");
        let (profile, hole) = (at(&fake, "call sets.Add"), at(&fake, sent));
        assert!(added < read && read < profile && profile < hole, "{:?}", fake.log());
        assert_eq!(count(&fake, "get data.HoleDiameter"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call data.Delete"), 0, "{:?}", fake.log());
        let (description, nominal) = (SIZE.to_owned(), Some(NOMINAL));
        let (tap_drill, minor) = (Some(TAP_DRILL), Some(MINOR));
        let read = ThreadRead { description, nominal, tap_drill, minor };
        assert_eq!(done.holes[0].thread, Some(read));
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_thread_solid_edge_does_not_give_is_refused_and_its_hole_data_deleted() {
    for (described, nominal, said) in [
        (
            "#1-64 UNC",
            NOMINAL,
            "Solid Edge does not offer the size \"1/4-20 UNC\" in the standard \"Test Inch\" (it \
             fell back to \"#1-64 UNC\")",
        ),
        ("", 0.0, "the standard \"Test Inch\" is not one of the hole databases installed"),
        (SIZE, 0.0, "read back no nominal diameter"),
    ] {
        let mut fake = threaded(described);
        fake.val("data", "ThreadNominalDiameter", Value::Float(nominal));
        let cause = cause(one(&fake, HoleShape::tapped(unc(ThreadDepth::Full), through())));
        assert!(cause.contains(said), "{cause}");
        let dropped = "so no hole was added at this centre; the unused hole data was deleted again";
        assert!(cause.contains(dropped), "{cause}");
        assert!(cause.ends_with("No hole of this call was added"), "{cause}");
        let deleted = at(&fake, "call data.Delete");
        assert!(at(&fake, "get data.ThreadMinorDiameter") < deleted, "{:?}", fake.log());
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_refused_put_deletes_the_hole_data_too() {
    let mut fake = threaded(SIZE);
    fake.refuse_put("data", "TreatmentType");
    let cause = cause(one(&fake, HoleShape::tapped(unc(ThreadDepth::Full), through())));
    assert!(cause.starts_with("HoleData.TreatmentType (put) failed"), "{cause}");
    assert!(cause.contains("the unused hole data was deleted again"), "{cause}");
    assert_eq!(count(&fake, "put data.ThreadDataByDescription"), 0, "{:?}", fake.log());
    assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
}

#[test]
fn a_delete_that_fails_is_said_and_the_hole_data_stays() {
    let mut fake = threaded("#1-64 UNC");
    fake.fail("data", "Delete", refused);
    let cause = cause(one(&fake, HoleShape::tapped(unc(ThreadDepth::Full), through())));
    let stays = "deleting the unused hole data did not work, so it stays in the document \
                 (HoleData.Delete failed";
    assert!(cause.contains(stays), "{cause}");
    assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn tapped_centres_closer_than_the_nominal_diameter_are_refused_before_any_profile() {
    let fake = threaded(SIZE);
    let near = (OFF_AXES.0 + 0.1 * IN, OFF_AXES.1);
    let wanted = spec(&[OFF_AXES, near], HoleShape::tapped(unc(ThreadDepth::Full), through()));
    let cause = cause(place(&fake, &mut parted(&fake), &wanted));
    assert!(cause.contains("Centres 1 and 2 are 0.1 in apart"), "{cause}");
    assert!(cause.contains("closer than the largest diameter (0.25 in)"), "{cause}");
    assert!(cause.contains("apart, so no hole was added at this centre"), "{cause}");
    assert_eq!(count(&fake, "call data.Delete"), 1, "{:?}", fake.log());
    assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
}
