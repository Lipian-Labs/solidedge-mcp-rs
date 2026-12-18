// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapped form of the hole tool, without Solid Edge: its arguments and refusals, the dry
//! run, and the answer with the thread read back and the volume at its minor diameter. The
//! standard is invented.

use std::f64::consts::PI;

use super::{args, blind, done, refusal, reg};
use crate::backend::modeling::hole::{HoleExtent, HoleKind, Thread, ThreadDepth, ThreadRead};
use crate::live::holes::{HoleArgs, hole_dry_run, hole_text, prepare_hole, volume_words};
use crate::live::modeling::UnitsArg;

/// What the hole database gives for 1/4-20 UNC (metres).
const NOMINAL: f64 = 0.00635;
const TAP_DRILL: f64 = 0.005_105_4;
const MINOR: f64 = 0.004_975_9;
/// The thread line of a right-hand 1/4-20 UNC thread over the full depth, in millimetres.
const THREAD_LINE: &str = "Thread read back: \"1/4-20 UNC\" from the hole database \"Test Inch\", \
    nominal diameter 6.35 mm, tap drill diameter 5.1054 mm, cut at the minor diameter 4.9759 mm; \
    thread depth the full depth of the hole; right-hand.";

/// A tapped 1/4-20 UNC hole through all at (10, 5) mm, its standard given with spaces.
fn tapped() -> HoleArgs {
    HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some(" Test Inch ".into()),
        size: Some("1/4-20 UNC ".into()),
        ..args()
    }
}

/// [`tapped`] 10 mm deep.
fn tapped_blind() -> HoleArgs {
    HoleArgs { depth: Some(10.0), through_all: None, ..tapped() }
}

/// What the hole data of 1/4-20 UNC reads back; `minor` may be missing.
fn thread_read(minor: Option<f64>) -> ThreadRead {
    let description = "1/4-20 UNC".to_owned();
    ThreadRead { description, nominal: Some(NOMINAL), tap_drill: Some(TAP_DRILL), minor }
}

/// A cylinder of the minor diameter `length` metres long.
fn cylinder(length: f64) -> f64 {
    PI * (MINOR / 2.0).powi(2) * length
}

#[test]
fn a_tapped_hole_takes_its_thread_trimmed_and_no_diameter() {
    for word in ["tapped", "Threaded", "thread", " tap "] {
        let spec = prepare_hole(&HoleArgs { kind: Some(word.into()), ..tapped() }, &reg()).unwrap();
        let (standard, size) = ("Test Inch".to_owned(), "1/4-20 UNC".to_owned());
        let thread = Thread { standard, size, depth: ThreadDepth::Full, left_handed: false };
        assert_eq!(spec.shape.kind, HoleKind::Tapped(thread), "{word}");
        assert_eq!((spec.shape.diameter, spec.shape.extent), (0.0, HoleExtent::ThroughAll));
    }
}

#[test]
fn a_thread_depth_arrives_in_metres_and_the_hand_as_asked() {
    let inch = HoleArgs {
        units: UnitsArg::In,
        depth: Some(1.0),
        thread_depth: Some(0.5),
        left_handed: Some(true),
        ..tapped_blind()
    };
    let spec = prepare_hole(&inch, &reg()).unwrap();
    let HoleKind::Tapped(thread) = &spec.shape.kind else { panic!("{spec:?}") };
    assert_eq!(thread.depth, ThreadDepth::Finite(0.5 * 0.0254));
    assert!(thread.left_handed);
}

#[test]
fn bad_tapped_arguments_are_refused_with_what_was_given() {
    let long = "x".repeat(65);
    for (bad, expected) in [
        (HoleArgs { standard: None, ..tapped() }, "A tapped hole needs `standard`"),
        (HoleArgs { standard: Some("  ".into()), ..tapped() }, "A tapped hole needs `standard`"),
        (HoleArgs { size: None, ..tapped() }, "A tapped hole needs `size`"),
        (HoleArgs { standard: Some(long), ..tapped() }, "`standard` is 65 characters long"),
        (
            HoleArgs { diameter: Some(6.0), ..tapped() },
            "`diameter` given for a tapped hole, whose diameter comes from its thread `size`",
        ),
        (
            HoleArgs { counterbore_diameter: Some(10.0), counterbore_depth: Some(3.0), ..tapped() },
            "A tapped hole cannot also be counterbored or countersunk yet: leave out \
             `counterbore_diameter`, `counterbore_depth`",
        ),
        (
            HoleArgs { countersink_diameter: Some(12.0), ..tapped() },
            "leave out `countersink_diameter`",
        ),
        (HoleArgs { thread_depth: Some(0.0), ..tapped() }, "`thread_depth` is 0 mm"),
        (HoleArgs { thread_depth: Some(-2.0), ..tapped() }, "`thread_depth` is -2 mm"),
        (
            HoleArgs { thread_depth: Some(12.0), ..tapped_blind() },
            "`thread_depth` is 12 mm, deeper than the hole's `depth` (10 mm)",
        ),
        (
            HoleArgs { standard: Some("Test Inch".into()), ..args() },
            "`standard` given for a simple hole, which does not take it",
        ),
        (
            HoleArgs {
                kind: Some("countersink".into()),
                countersink_diameter: Some(12.0),
                thread_depth: Some(3.0),
                left_handed: Some(true),
                ..args()
            },
            "`thread_depth`, `left_handed` given for a countersink hole",
        ),
        (
            HoleArgs { kind: Some("counterbore".into()), size: Some("M6".into()), ..blind() },
            "`size` given for a counterbore hole",
        ),
    ] {
        let err = refusal(&bad);
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn a_tapped_dry_run_says_the_size_is_checked_when_the_hole_is_made() {
    let text = hole_dry_run(&prepare_hole(&tapped(), &reg()).unwrap());
    let expected = "Dry run: doc-1 would get 1 tapped hole(s) of size \"1/4-20 UNC\" from the hole \
                    database \"Test Inch\", right-hand thread to the full depth of the hole, \
                    through all on reference plane 1, into its right side, at (10 mm, 5 mm). A \
                    through-all hole is as long as the part is thick there, so no volume is \
                    calculated to compare with. The size is checked when the hole is made: Solid \
                    Edge has no call that lists the sizes of a hole database, and a dry run \
                    sends nothing.";
    assert!(text.starts_with(expected), "{text}");
    let blind = HoleArgs { thread_depth: Some(8.0), left_handed: Some(true), ..tapped_blind() };
    let text = hole_dry_run(&prepare_hole(&blind, &reg()).unwrap());
    assert!(text.contains("left-hand thread to 8 mm, 10 mm deep with a flat bottom"), "{text}");
    assert!(text.contains("which Solid Edge gives when the hole is made, so no volume"), "{text}");
    assert!(text.contains("The size is checked when the hole is made"), "{text}");
}

#[test]
fn a_tapped_hole_reports_its_thread_as_read_back() {
    let spec = prepare_hole(&tapped(), &reg()).unwrap();
    let mut placed = done(1.9e-5);
    placed.holes[0].thread = Some(thread_read(Some(MINOR)));
    let text = hole_text(&spec, &placed).unwrap();
    for expected in [
        "Placed 1 tapped hole(s) of size \"1/4-20 UNC\" from the hole database \"Test Inch\", \
         right-hand thread to the full depth of the hole, through all in doc-1 on reference \
         plane 1 (\"Top\"), into its right side.\n",
        THREAD_LINE,
        "no volume is calculated to compare with",
        "   Volume removed: 1.000000e-6 m^3 (0.061024 in^3).",
        "se_variable_set",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_tapped_hole_is_compared_with_a_cylinder_of_its_minor_diameter() {
    let asked = HoleArgs { thread_depth: Some(8.0), left_handed: Some(true), ..tapped_blind() };
    let spec = prepare_hole(&asked, &reg()).unwrap();
    let calculated = cylinder(0.01);
    let mut whole = done(2.0e-5 - calculated);
    whole.holes[0].thread = Some(thread_read(Some(MINOR)));
    let text = hole_text(&spec, &whole).unwrap();
    assert!(text.contains("thread depth 8 mm; left-hand."), "{text}");
    let said = format!("Calculated: a hole of this shape removes {}", volume_words(calculated));
    assert!(text.contains(&said), "{said}: {text}");
    assert!(said.contains("1.944613e-7 m^3"), "{said}");
    assert!(!text.contains("only partly met material"), "{text}");

    let mut half = done(2.0e-5 - calculated / 2.0);
    half.holes[0].thread = Some(thread_read(Some(MINOR)));
    let text = hole_text(&spec, &half).unwrap();
    assert!(text.contains("the hole only partly met material"), "{text}");

    let mut unread = done(2.0e-5 - calculated / 2.0);
    unread.holes[0].thread = Some(thread_read(None));
    let text = hole_text(&spec, &unread).unwrap();
    assert!(text.contains("cut at the minor diameter not answered"), "{text}");
    assert!(text.contains("The thread's minor diameter could not be read"), "{text}");
    assert!(!text.contains("only partly met material"), "{text}");
}
