// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pipe thread sizes against the scripted double: the family is read once the size is checked,
//! a pipe size gets its own label and its table data read, a standard one neither; a table
//! data member that is not answered does not fail the hole; and a modelled thread on a tapered
//! pipe size is refused before any profile or hole, its hole data deleted again. The standard
//! is invented; the table data is what Solid Edge 2026 read for 1/8-27 NPT.

use se_com::automation::Value;

use super::fake::Fake;
use super::hole::{cause, count, one};
use super::hole_options::{first, once};
use super::tapped::{FAMILY_READ, threaded, unc};
use crate::backend::modeling::hole::{
    HoleExtent, HoleShape, PipeRead, Thread, ThreadDepth, ThreadFamily,
};

/// A tapered and a straight pipe size.
const NPT: &str = "1/8-27 NPT";
const NPSM: &str = "1/8-27 NPSM";
/// The table data the scripted hole data reads (metres, and radians for the taper angle).
const EXTERNAL: f64 = 0.010_287;
const OUTSIDE: f64 = 0.009_966_96;
const INSIDE: f64 = 0.006_924_04;
const HEIGHT: f64 = 0.000_751_84;
const LOCATION: i64 = 4;
const OFFSET: f64 = 0.0;
const TAPER_RAD: f64 = 0.043_633_231_3;
/// The table data members, in the order they are read.
const TABLE: [&str; 8] = [
    "InternalThreadDescription",
    "ThreadExternalDiameter",
    "OutsideEffectiveThreadLength",
    "InsideEffectiveThreadLength",
    "ThreadHeight",
    "ThreadLocation",
    "ThreadOffset",
    "ThreadTaperAngle",
];
/// The label every tapped hole gets before its size.
const STANDARD_LABEL: &str = "put data.SubType=Standard Thread";

/// A right-hand thread of `size` over the full depth, modelled when `physical`.
fn thread(size: &str, physical: bool) -> Thread {
    Thread { size: size.to_owned(), physical, ..unc(ThreadDepth::Full) }
}

/// A tapped hole of `size` through all, its thread modelled when `physical`.
fn through(size: &str, physical: bool) -> HoleShape {
    HoleShape::tapped(thread(size, physical), HoleExtent::ThroughAll)
}

/// A part whose hole data reads back the thread `size`, the family number `setting` (no
/// answer for `None`) and the table data, and whose holes read their thread as modelled.
fn piped(size: &str, setting: Option<Value>) -> Fake {
    let mut fake = threaded(size);
    match setting {
        Some(setting) => fake.val("data", "ThreadSetting", setting),
        None => fake.unset("data", "ThreadSetting"),
    }
    fake.val("data", "InternalThreadDescription", Value::Str(NPT.to_owned()));
    for (member, metres) in [
        ("ThreadExternalDiameter", EXTERNAL),
        ("OutsideEffectiveThreadLength", OUTSIDE),
        ("InsideEffectiveThreadLength", INSIDE),
        ("ThreadHeight", HEIGHT),
        ("ThreadOffset", OFFSET),
        ("ThreadTaperAngle", TAPER_RAD),
    ] {
        fake.val("data", member, Value::Float(metres));
    }
    fake.val("data", "ThreadLocation", Value::Int(LOCATION));
    fake.val("hole", "CreatePhysicalThread", Value::Bool(true));
    fake
}

/// What [`piped`] reads as table data.
fn table_data() -> PipeRead {
    PipeRead {
        description: Some(NPT.to_owned()),
        external_diameter: Some(EXTERNAL),
        outside_length: Some(OUTSIDE),
        inside_length: Some(INSIDE),
        height: Some(HEIGHT),
        location: Some(LOCATION),
        offset: Some(OFFSET),
        taper_angle_rad: Some(TAPER_RAD),
    }
}

/// [`table_data`] without the answer of `member`.
fn table_data_without(member: &str) -> PipeRead {
    let mut data = table_data();
    match member {
        "InternalThreadDescription" => data.description = None,
        "ThreadExternalDiameter" => data.external_diameter = None,
        "OutsideEffectiveThreadLength" => data.outside_length = None,
        "InsideEffectiveThreadLength" => data.inside_length = None,
        "ThreadHeight" => data.height = None,
        "ThreadLocation" => data.location = None,
        "ThreadOffset" => data.offset = None,
        "ThreadTaperAngle" => data.taper_angle_rad = None,
        other => panic!("{other} is not a table data member"),
    }
    data
}

/// The puts of `SubType` on the hole data, in order.
fn labels(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|line| line.starts_with("put data.SubType=")).collect()
}

#[test]
fn the_family_is_read_after_the_size_and_only_a_pipe_size_gets_a_label_and_table_data() {
    let (straight, tapered) = (ThreadFamily::StraightPipe, ThreadFamily::TaperedPipe);
    for (setting, family, label) in [
        (Some(Value::Int(164)), Some(ThreadFamily::Standard), None),
        (Some(Value::Int(165)), Some(straight), Some("put data.SubType=Straight Pipe Thread")),
        (Some(Value::Int(166)), Some(tapered), Some("put data.SubType=Tapered Pipe Thread")),
        // An answer that is none of the three, or none: the family is not known and the hole
        // is made as a standard one.
        (Some(Value::Int(167)), None, None),
        (Some(Value::Str("166".to_owned())), None, None),
        (None, None, None),
    ] {
        let fake = piped(NPT, setting.clone());
        let done = one(&fake, through(NPT, false)).unwrap();
        let minor = first(&fake, "get data.ThreadMinorDiameter");
        let (read, profile) = (once(&fake, FAMILY_READ), first(&fake, "call sets.Add"));
        assert!(minor < read && read < profile, "{setting:?}: {:?}", fake.log());
        let expected: Vec<&str> = [STANDARD_LABEL].into_iter().chain(label).collect();
        assert_eq!(labels(&fake), expected, "{setting:?}: {:?}", fake.log());
        // The label resets part of the size, so the size is put again right after it.
        let sizes = format!("put data.ThreadDataByDescription={NPT}");
        assert_eq!(count(&fake, &sizes), 1 + usize::from(label.is_some()), "{setting:?}");
        let mut last = label.map_or(read, |label| once(&fake, label));
        if label.is_some() {
            let again = fake.log().iter().rposition(|line| *line == sizes).unwrap();
            assert_eq!(again, last + 1, "{setting:?}: {:?}", fake.log());
            last = again;
        }
        assert!(read <= last, "{setting:?}: {:?}", fake.log());
        for member in TABLE {
            let line = format!("get data.{member}");
            assert_eq!(count(&fake, &line), usize::from(label.is_some()), "{line}");
            if label.is_some() {
                let place = once(&fake, &line);
                assert!(last < place && place < profile, "{line}: {:?}", fake.log());
                last = place;
            }
        }
        let thread = done.holes[0].thread.as_ref().unwrap();
        assert_eq!(thread.family, family, "{setting:?}");
        assert_eq!(thread.pipe, label.map(|_| table_data()), "{setting:?}");
        assert!(!thread.physical, "{thread:?}");
        assert_eq!(count(&fake, "call holes.AddThroughAll(profile,2,data)"), 1);
        assert_eq!(count(&fake, "call data.Delete"), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_table_data_member_that_is_not_answered_is_left_out_and_the_hole_is_made() {
    for member in TABLE {
        let mut fake = piped(NPT, Some(Value::Int(166)));
        fake.unset("data", member);
        let done = one(&fake, through(NPT, false)).unwrap();
        let thread = done.holes[0].thread.as_ref().unwrap();
        assert_eq!(thread.family, Some(ThreadFamily::TaperedPipe), "{member}");
        assert_eq!(thread.pipe, Some(table_data_without(member)), "{member}");
        assert_eq!(done.holes[0].name.as_deref(), Some("Hole_1"), "{member}");
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_modelled_thread_on_a_tapered_pipe_size_is_refused_and_its_hole_data_deleted() {
    let finite = HoleExtent::Finite { depth: super::IN, bottom_angle_deg: None };
    for extent in [HoleExtent::ThroughAll, finite, HoleExtent::ThroughNext] {
        let fake = piped(NPT, Some(Value::Int(166)));
        let cause = cause(one(&fake, HoleShape::tapped(thread(NPT, true), extent)));
        for said in [
            "Solid Edge does not model a tapered pipe thread, and the size \"1/8-27 NPT\" of the \
             standard \"Test Inch\" is one",
            "the solid is the same as with a cosmetic thread",
            "leave `physical_thread` out for this size, so no hole was added at this centre; the \
             unused hole data was deleted again",
        ] {
            assert!(cause.contains(said), "{extent:?} {said}: {cause}");
        }
        assert!(cause.ends_with("No hole of this call was added"), "{cause}");
        let (read, deleted) = (once(&fake, FAMILY_READ), once(&fake, "call data.Delete"));
        assert!(read < deleted, "{:?}", fake.log());
        // Nothing more is put or read, and no profile or hole is made.
        assert_eq!(labels(&fake), [STANDARD_LABEL], "{:?}", fake.log());
        for member in TABLE {
            assert_eq!(count(&fake, &format!("get data.{member}")), 0, "{:?}", fake.log());
        }
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_modelled_thread_is_taken_on_a_straight_pipe_size_and_a_size_of_unknown_family() {
    for (setting, family) in [
        (Some(Value::Int(165)), Some(ThreadFamily::StraightPipe)),
        (Some(Value::Int(164)), Some(ThreadFamily::Standard)),
        (None, None),
    ] {
        let fake = piped(NPSM, setting);
        let done = one(&fake, through(NPSM, true)).unwrap();
        assert_eq!(count(&fake, "call holes.AddThroughAllEx(profile,2,data,true)"), 1);
        let thread = done.holes[0].thread.as_ref().unwrap();
        assert_eq!(thread.family, family);
        assert!(thread.physical, "{thread:?}");
        assert_eq!(count(&fake, "call data.Delete"), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}
