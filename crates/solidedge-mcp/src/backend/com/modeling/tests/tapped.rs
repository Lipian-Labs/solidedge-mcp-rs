// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tapped holes against the scripted double: the hole data's thread put in order and read
//! back before any profile or feature, and refused (the hole data deleted again) when Solid
//! Edge gives another thread or none; a modelled thread added with the `Ex` calls and read
//! back from the feature, which is deleted again when it was not modelled. The standard is
//! invented.

use se_com::automation::Value;

use super::fake::{Fake, refused};
use super::hole::{OFF_AXES, cause, count, drilled, one, parted, place, spec};
use super::{DIAMETER, IN};
use crate::backend::modeling::hole::thread::TAPPED_ADD_DIAMETER_M;
use crate::backend::modeling::hole::{
    HoleExtent, HoleKind, HoleShape, Thread, ThreadDepth, ThreadFamily, ThreadRead,
};

/// The size asked for, and what the scripted thread table gives for it (metres).
pub(super) const SIZE: &str = "1/4-20 UNC";
const NOMINAL: f64 = 0.00635;
const TAP_DRILL: f64 = 0.005_105_4;
const MINOR: f64 = 0.004_975_9;
/// The puts every tapped hole starts with, in order: `Fit` before the size.
const FIRST_PUTS: [&str; 5] = [
    "put data.Standard=Test Inch",
    "put data.SubType=Standard Thread",
    "put data.TreatmentType=37",
    "put data.Fit=Exact",
    "put data.ThreadDataByDescription=1/4-20 UNC",
];
/// The read-back of a modelled thread on the hole feature.
const MODELLED_READ: &str = "get hole.CreatePhysicalThread";
/// The read of the family of the size, once the size is checked: every tapped hole sends it.
pub(super) const FAMILY_READ: &str = "get data.ThreadSetting";
/// What the scripted hole data answers to it unless a test says otherwise: a standard thread.
const STANDARD_FAMILY: i64 = 164;

/// A right-hand thread of [`SIZE`] from the invented hole database "Test Inch".
pub(super) fn unc(depth: ThreadDepth) -> Thread {
    let (standard, size) = ("Test Inch".to_owned(), SIZE.to_owned());
    Thread { standard, size, depth, left_handed: false, physical: false }
}

/// A tapped hole of [`SIZE`] of `extent` whose thread is to be modelled.
pub(super) fn modelled(extent: HoleExtent) -> HoleShape {
    HoleShape::tapped(Thread { physical: true, ..unc(ThreadDepth::Full) }, extent)
}

fn through() -> HoleExtent {
    HoleExtent::ThroughAll
}

fn finite() -> HoleExtent {
    HoleExtent::Finite { depth: IN, bottom_angle_deg: None }
}

/// A part whose holes come out OK and whose hole data reads back the thread `described`,
/// with the diameters of [`SIZE`], as a standard thread.
pub(super) fn threaded(described: &str) -> Fake {
    let simple = HoleShape { diameter: DIAMETER, kind: HoleKind::Simple, extent: through() };
    let mut f = drilled(&simple);
    f.val("data", "ThreadDescription", Value::Str(described.to_owned()));
    f.val("data", "ThreadNominalDiameter", Value::Float(NOMINAL));
    f.val("data", "ThreadTapDrillDiameter", Value::Float(TAP_DRILL));
    f.val("data", "ThreadMinorDiameter", Value::Float(MINOR));
    f.val("data", "ThreadSetting", Value::Int(STANDARD_FAMILY));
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
        let (read, family) = (at(&fake, "get data.ThreadMinorDiameter"), at(&fake, FAMILY_READ));
        let (profile, hole) = (at(&fake, "call sets.Add"), at(&fake, sent));
        assert!(added < read && read < family && family < profile, "{:?}", fake.log());
        assert!(profile < hole && count(&fake, FAMILY_READ) == 1, "{:?}", fake.log());
        assert_eq!(count(&fake, "get data.HoleDiameter"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call data.Delete"), 0, "{:?}", fake.log());
        // A cosmetic thread keeps the plain call and is not asked whether it was modelled.
        assert_eq!(count(&fake, MODELLED_READ), 0, "{:?}", fake.log());
        let (description, nominal) = (SIZE.to_owned(), Some(NOMINAL));
        let (tap_drill, minor) = (Some(TAP_DRILL), Some(MINOR));
        let (physical, family, pipe) = (false, Some(ThreadFamily::Standard), None);
        let read = ThreadRead { description, nominal, tap_drill, minor, physical, family, pipe };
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

#[test]
fn a_modelled_thread_is_added_with_the_ex_call_and_read_back_from_the_feature() {
    for (extent, sent, plain) in [
        (through(), "call holes.AddThroughAllEx(profile,2,data,true)", "call holes.AddThroughAll("),
        (finite(), "call holes.AddFiniteEx(profile,2,0.0254,data,true)", "call holes.AddFinite("),
    ] {
        let mut fake = threaded(SIZE);
        fake.val("hole", "CreatePhysicalThread", Value::Bool(true));
        let done = one(&fake, modelled(extent)).unwrap();
        let (fit, size) = (at(&fake, "put data.Fit=Exact"), at(&fake, FIRST_PUTS[4]));
        let (added, read) = (at(&fake, sent), at(&fake, MODELLED_READ));
        let named = at(&fake, "get hole.Name");
        assert!(fit < size && size < added && added < read && read < named, "{:?}", fake.log());
        assert_eq!(count(&fake, plain), 0, "{:?}", fake.log());
        let thread = done.holes[0].thread.as_ref().unwrap();
        assert!(thread.physical, "{thread:?}");
        assert_eq!(done.holes[0].name.as_deref(), Some("Hole_1"));
        assert_eq!(count(&fake, "call hole.Delete"), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_thread_that_was_not_modelled_deletes_the_hole_and_names_the_cause() {
    for answer in [Some(Value::Bool(false)), Some(Value::Int(0)), None] {
        let mut fake = threaded(SIZE);
        if let Some(answer) = answer.clone() {
            fake.val("hole", "CreatePhysicalThread", answer);
        }
        let cause = cause(one(&fake, modelled(through())));
        for said in [
            "the thread of size \"1/4-20 UNC\" from the hole database \"Test Inch\" of the hole \
             at centre 1 of 1 (0.5 in, 0.5 in) could not be modelled",
            "Solid Edge made the hole with a cosmetic thread and no error",
            "so the feature and its profile were deleted again",
            "that size has no pitch in the hole database, which Solid Edge reads when it starts",
            "Without `physical_thread` the hole gets a cosmetic thread.",
            "No hole of this call was added",
        ] {
            assert!(cause.contains(said), "{answer:?} {said}: {cause}");
        }
        let read = at(&fake, MODELLED_READ);
        let (hole, set) = (at(&fake, "call hole.Delete"), at(&fake, "call set.Delete"));
        assert!(read < hole && hole < set, "{:?}", fake.log());
        assert_eq!(count(&fake, "get hole.Name"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "put profile.Visible"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call view.Fit"), 1, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_thread_not_modelled_at_a_later_centre_names_the_holes_that_stay() {
    let mut fake = threaded(SIZE);
    fake.val("hole", "CreatePhysicalThread", Value::Bool(true));
    // Once the first hole's name was read, the next hole's thread is not modelled.
    fake.effect(("hole", "Name"), ("hole", "CreatePhysicalThread"), Value::Bool(false));
    let wanted = spec(&[OFF_AXES, (-OFF_AXES.0, OFF_AXES.1)], modelled(through()));
    let cause = cause(place(&fake, &mut parted(&fake), &wanted));
    let later = "of the hole at centre 2 of 2 (-0.5 in, 0.5 in) could not be modelled";
    assert!(cause.contains(later), "{cause}");
    let stay = "The first 1 centre(s) of this call got their holes, which stay: Hole_1";
    assert!(cause.ends_with(stay), "{cause}");
    assert_eq!(count(&fake, "call hole.Delete"), 1, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_refused_ex_call_deletes_the_unfinished_profile_and_fails() {
    let mut fake = threaded(SIZE);
    fake.fail("holes", "AddFiniteEx", refused);
    let cause = cause(one(&fake, modelled(finite())));
    assert!(cause.starts_with("Holes.AddFiniteEx failed"), "{cause}");
    assert!(cause.contains("the unfinished profile of this centre was deleted again"), "{cause}");
    assert_eq!(count(&fake, MODELLED_READ), 0, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}
