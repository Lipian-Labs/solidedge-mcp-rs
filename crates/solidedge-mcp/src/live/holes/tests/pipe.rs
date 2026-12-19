// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pipe thread sizes in the hole tool's answer, without Solid Edge: the thread line names a
//! pipe family and gives its table data in the call's units, a standard thread's line stays as
//! it was, and a tapered pipe hole whose thread is shorter than the hole is compared with no
//! calculated volume. The standard is invented; the table data is what Solid Edge 2026 read
//! for 1/8-27 NPT and 1/8-27 NPSM.

use std::f64::consts::PI;

use super::{args, done, reg};
use crate::backend::modeling::hole::{PipeRead, ThreadFamily, ThreadRead};
use crate::live::holes::{HoleArgs, hole_dry_run, hole_text, prepare_hole};
use crate::live::modeling::UnitsArg;

/// The tapered and the straight pipe size.
const NPT: &str = "1/8-27 NPT";
const NPSM: &str = "1/8-27 NPSM";
/// The diameters of 1/8-27 NPT (metres).
const NOMINAL: f64 = 0.010_287;
const TAP_DRILL: f64 = 0.008_610_6;
const MINOR: f64 = 0.009_057_64;
/// `ThreadTaperAngle` as Solid Edge reads it for every thread (radians): 2.5 degrees.
const TAPER_RAD: f64 = 0.043_633_231_3;
/// What the answer says in place of a calculated volume.
const WIDER: &str = "Solid Edge cuts this hole wider than the cylinder below the thread (a \
    tapered pipe thread with a `thread_depth` shorter than the hole), so no volume is calculated \
    to compare with.";
/// The start of every thread line's last part.
const HAND: &str = "; right-hand";

/// A tapped hole of `size` through all at (10, 5) mm.
fn tapped(size: &str) -> HoleArgs {
    HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some("Test Inch".into()),
        size: Some(size.into()),
        ..args()
    }
}

/// What the hole data of `size` reads back, with the diameters of 1/8-27 NPT.
fn read(size: &str, family: Option<ThreadFamily>, pipe: Option<PipeRead>) -> ThreadRead {
    let description = size.to_owned();
    let (nominal, tap_drill, minor) = (Some(NOMINAL), Some(TAP_DRILL), Some(MINOR));
    ThreadRead { description, nominal, tap_drill, minor, physical: false, family, pipe }
}

/// The table data of 1/8-27 NPT.
fn npt_data() -> PipeRead {
    PipeRead {
        description: Some(NPT.to_owned()),
        external_diameter: Some(0.010_287),
        outside_length: Some(0.009_966_96),
        inside_length: Some(0.006_924_04),
        height: Some(0.000_751_84),
        location: Some(4),
        offset: Some(0.0),
        taper_angle_rad: Some(TAPER_RAD),
    }
}

/// The table data of 1/8-27 NPSM: no description, and lengths and a height of zero.
fn npsm_data() -> PipeRead {
    PipeRead {
        description: Some(String::new()),
        external_diameter: Some(0.008_277_86),
        outside_length: Some(0.0),
        inside_length: Some(0.0),
        height: Some(0.0),
        ..npt_data()
    }
}

/// The thread line of the answer for `asked`, whose first hole's data read back `read`.
fn thread_line(asked: &HoleArgs, read: ThreadRead) -> String {
    let spec = prepare_hole(asked, &reg()).unwrap();
    let mut placed = done(1.9e-5);
    placed.holes[0].thread = Some(read);
    let text = hole_text(&spec, &placed).unwrap();
    let line = text.lines().find(|line| line.starts_with("Thread read back:"));
    line.unwrap_or_else(|| panic!("{text}")).to_owned()
}

/// What follows the hand in the thread line of a tapered pipe size that read back `pipe`.
fn tapered_tail(asked: &HoleArgs, pipe: Option<PipeRead>) -> String {
    let line = thread_line(asked, read(NPT, Some(ThreadFamily::TaperedPipe), pipe));
    let (_, tail) = line.split_once(HAND).unwrap_or_else(|| panic!("{line}"));
    tail.to_owned()
}

#[test]
fn the_thread_line_names_a_pipe_family_and_its_table_data() {
    let standard = "cut at the minor diameter 9.05764 mm; thread depth the full depth of the \
                    hole; right-hand.";
    for (size, family, pipe, ending) in [
        ("1/4-20 UNC", Some(ThreadFamily::Standard), None, standard),
        ("1/4-20 UNC", None, None, standard),
        // A standard thread's line says nothing of table data, even when some was read.
        ("1/4-20 UNC", Some(ThreadFamily::Standard), Some(npt_data()), standard),
        (
            NPT,
            Some(ThreadFamily::TaperedPipe),
            Some(npt_data()),
            "; right-hand; a tapered pipe thread, an internal thread: internal thread \
             description \"1/8-27 NPT\", pipe outside diameter 10.287 mm, effective thread \
             length 9.96696 mm outside and 6.92404 mm inside, thread height 0.75184 mm, thread \
             taper 2.5 degrees per side (table data: the hole is cut as a cylinder).",
        ),
        (
            NPSM,
            Some(ThreadFamily::StraightPipe),
            Some(npsm_data()),
            "; right-hand; a straight pipe thread, an internal thread: external diameter \
             8.27786 mm (table data).",
        ),
    ] {
        let line = thread_line(&tapped(size), read(size, family, pipe));
        let start = format!("Thread read back: \"{size}\" from the hole database \"Test Inch\"");
        assert!(line.starts_with(&start), "{size}: {line}");
        assert!(line.ends_with(ending), "{size} {family:?}: {line}");
        assert_eq!(line.contains("pipe thread"), family.is_some_and(ThreadFamily::is_pipe));
    }
}

#[test]
fn the_taper_angle_is_read_in_radians_and_given_in_degrees() {
    for (radians, said) in [
        (TAPER_RAD, "thread taper 2.5 degrees per side"),
        (1.7899_f64.to_radians(), "thread taper 1.7899 degrees per side"),
        (PI / 60.0, "thread taper 3 degrees per side"),
        (0.0, "thread taper 0 degrees per side"),
    ] {
        let pipe = PipeRead { taper_angle_rad: Some(radians), ..npt_data() };
        let tail = tapered_tail(&tapped(NPT), Some(pipe));
        assert!(tail.contains(said), "{radians}: {tail}");
    }
}

#[test]
fn table_data_that_reads_zero_or_was_not_answered_is_left_out() {
    let note = " (table data: the hole is cut as a cylinder).";
    let inch = HoleArgs { units: UnitsArg::In, ..tapped(NPT) };
    let none = PipeRead::default;
    for (asked, pipe, expected) in [
        (tapped(NPT), None, "; a tapered pipe thread".to_owned()),
        (tapped(NPT), Some(none()), "; a tapered pipe thread".to_owned()),
        (
            tapped(NPT),
            Some(PipeRead { outside_length: Some(0.009_966_96), ..none() }),
            "; a tapered pipe thread: effective thread length 9.96696 mm outside".to_owned(),
        ),
        (
            tapped(NPT),
            Some(PipeRead { inside_length: Some(0.006_924_04), height: Some(0.0), ..none() }),
            "; a tapered pipe thread: effective thread length 6.92404 mm inside".to_owned(),
        ),
        (
            tapped(NPT),
            Some(PipeRead { location: Some(5), offset: Some(0.001), ..none() }),
            "; a tapered pipe thread: thread offset 1 mm, thread location 5".to_owned(),
        ),
        (
            tapped(NPT),
            Some(PipeRead { location: Some(4), taper_angle_rad: None, ..none() }),
            "; a tapered pipe thread, an internal thread".to_owned(),
        ),
        (
            inch,
            Some(PipeRead { external_diameter: Some(0.010_287), ..none() }),
            "; a tapered pipe thread: pipe outside diameter 0.405 in".to_owned(),
        ),
    ] {
        assert_eq!(tapered_tail(&asked, pipe.clone()), format!("{expected}{note}"), "{pipe:?}");
    }
}

#[test]
fn a_straight_pipe_thread_gives_no_taper_angle() {
    let pipe = PipeRead { taper_angle_rad: Some(TAPER_RAD), ..npsm_data() };
    let line = thread_line(&tapped(NPSM), read(NPSM, Some(ThreadFamily::StraightPipe), Some(pipe)));
    assert!(!line.contains("thread taper"), "{line}");
    assert!(!line.contains("effective thread length"), "{line}");
    assert!(!line.contains("thread height"), "{line}");
}

#[test]
fn a_tapered_pipe_hole_with_a_shorter_thread_is_compared_with_no_calculated_volume() {
    let tapered = Some(ThreadFamily::TaperedPipe);
    let straight = Some(ThreadFamily::StraightPipe);
    // A cylinder of the minor diameter 12 mm long; every hole here removes half of it.
    let cylinder = PI * (MINOR / 2.0).powi(2) * 0.012;
    for (family, thread_depth, wider) in [
        (tapered, Some(6.0), true),
        (tapered, Some(12.0), false),
        (tapered, None, false),
        (straight, Some(6.0), false),
        (Some(ThreadFamily::Standard), Some(6.0), false),
        (None, Some(6.0), false),
    ] {
        let asked = HoleArgs { depth: Some(12.0), through_all: None, thread_depth, ..tapped(NPT) };
        let spec = prepare_hole(&asked, &reg()).unwrap();
        let mut placed = done(2.0e-5 - cylinder / 2.0);
        placed.holes[0].thread = Some(read(NPT, family, None));
        let text = hole_text(&spec, &placed).unwrap();
        let said = (text.contains(WIDER), text.contains("Calculated: a hole of this shape"));
        assert_eq!(said, (wider, !wider), "{family:?} {thread_depth:?}: {text}");
        let short = text.contains("the hole only partly met material");
        assert_eq!(short, !wider, "{family:?} {thread_depth:?}: {text}");
    }
}

#[test]
fn a_dry_run_of_a_pipe_size_keeps_the_wording_of_a_tapped_hole() {
    let asked =
        HoleArgs { depth: Some(12.0), through_all: None, thread_depth: Some(6.0), ..tapped(NPT) };
    let text = hole_dry_run(&prepare_hole(&asked, &reg()).unwrap());
    assert!(text.contains("of size \"1/8-27 NPT\" from the hole database"), "{text}");
    assert!(text.contains("which Solid Edge gives when the hole is made, so no volume"), "{text}");
    assert!(text.contains("The size is checked when the hole is made"), "{text}");
    assert!(!text.contains(WIDER), "{text}");
}
