// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapped form of the hole tool, without Solid Edge: its arguments and refusals, the dry
//! run, and the answer with the thread read back and the volume at its minor diameter, for a
//! cosmetic and a modelled thread. The standard is invented.

use std::f64::consts::PI;

use super::{args, blind, done, refusal, reg};
use crate::backend::modeling::hole::{HoleExtent, HoleKind, Thread, ThreadDepth, ThreadRead};
use crate::live::holes::{HoleArgs, hole_dry_run, hole_text, prepare_hole, volume_words};
use crate::live::modeling::UnitsArg;

/// What the hole database gives for 1/4-20 UNC (metres).
const NOMINAL: f64 = 0.00635;
const TAP_DRILL: f64 = 0.005_105_4;
const MINOR: f64 = 0.004_975_9;
/// How many times the cylinder of its minor diameter a modelled thread removes: measured on
/// an M6 thread 10 mm deep (247.53 mm^3 against a cylinder of about 190).
const MODELLED_SHARE: f64 = 1.3;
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
    let (nominal, tap_drill) = (Some(NOMINAL), Some(TAP_DRILL));
    let (physical, family, pipe) = (false, None, None);
    ThreadRead { description, nominal, tap_drill, minor, physical, family, pipe }
}

/// [`thread_read`] of a thread that was modelled.
fn modelled_read() -> ThreadRead {
    ThreadRead { physical: true, ..thread_read(Some(MINOR)) }
}

/// [`tapped`] with its thread modelled.
fn physical() -> HoleArgs {
    HoleArgs { physical_thread: Some(true), ..tapped() }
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
        let depth = ThreadDepth::Full;
        let thread = Thread { standard, size, depth, left_handed: false, physical: false };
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

#[test]
fn a_physical_thread_is_asked_only_when_given_true() {
    for (given, expected) in [(None, false), (Some(false), false), (Some(true), true)] {
        let spec = prepare_hole(&HoleArgs { physical_thread: given, ..tapped() }, &reg()).unwrap();
        assert_eq!(spec.shape.models_thread(), expected, "{given:?}");
    }
}

#[test]
fn a_physical_thread_is_refused_for_every_kind_but_tapped() {
    let counterbore = HoleArgs {
        kind: Some("counterbore".into()),
        counterbore_diameter: Some(10.0),
        counterbore_depth: Some(3.0),
        ..blind()
    };
    let countersink =
        HoleArgs { kind: Some("countersink".into()), countersink_diameter: Some(12.0), ..args() };
    let kinds = [(args(), "simple"), (counterbore, "counterbore"), (countersink, "countersink")];
    for (other, kind) in kinds {
        for given in [true, false] {
            let err = refusal(&HoleArgs { physical_thread: Some(given), ..other.clone() });
            let expected = format!("`physical_thread` given for a {kind} hole, which does not");
            assert!(err.contains(&expected), "{expected}: {err}");
        }
    }
}

#[test]
fn a_physical_dry_run_says_the_thread_is_modelled_and_confirmed_when_the_hole_is_made() {
    for (asked, extent, calculated) in [
        (physical(), "through all", "no volume is calculated to compare with"),
        (
            HoleArgs { depth: Some(10.0), through_all: None, ..physical() },
            "10 mm deep with a flat bottom",
            "which Solid Edge gives when the hole is made, so no volume",
        ),
    ] {
        let text = hole_dry_run(&prepare_hole(&asked, &reg()).unwrap());
        let shape = format!(
            "1 tapped hole(s) of size \"1/4-20 UNC\" from the hole database \"Test Inch\", \
             right-hand modelled thread to the full depth of the hole, {extent} on reference \
             plane 1"
        );
        assert!(text.contains(&shape), "{shape}: {text}");
        assert!(text.contains(calculated), "{calculated}: {text}");
        assert!(text.contains("The size is checked when the hole is made"), "{text}");
        let later = "Whether the thread can be modelled is known only when the hole is made: the \
                     size needs a pitch in the hole database";
        assert!(text.contains(later), "{text}");
    }
    let cosmetic = hole_dry_run(&prepare_hole(&tapped(), &reg()).unwrap());
    assert!(!cosmetic.contains("modelled"), "{cosmetic}");
}

#[test]
fn a_modelled_thread_is_said_and_its_larger_removal_is_not_a_problem() {
    let asked = HoleArgs { depth: Some(10.0), through_all: None, ..physical() };
    let spec = prepare_hole(&asked, &reg()).unwrap();
    let plain = cylinder(0.01);
    let mut more = done(2.0e-5 - plain * MODELLED_SHARE);
    more.holes[0].thread = Some(modelled_read());
    let text = hole_text(&spec, &more).unwrap();
    for expected in [
        "right-hand modelled thread to the full depth of the hole, 10 mm deep",
        "tap drill diameter 5.1054 mm, minor diameter 4.9759 mm, the thread modelled in the solid \
         (a physical thread); thread depth the full depth of the hole; right-hand.",
        "Calculated: a plain hole at the thread's minor diameter removes 1.944613e-7 m^3",
        "The modelled thread removes more than that, so only a removal below it is reported.",
        "se_variable_set",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("cut at the minor diameter"), "{text}");
    assert!(!text.contains("only partly met material"), "{text}");

    let mut half = done(2.0e-5 - plain / 2.0);
    half.holes[0].thread = Some(modelled_read());
    let text = hole_text(&spec, &half).unwrap();
    assert!(text.contains("the hole only partly met material"), "{text}");
}
