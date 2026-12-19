// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pipe threads (no Solid Edge): the family a `ThreadSetting` number names, the label a pipe
//! family gets, when a thread stops short of its hole, and the cylinder a cosmetic pipe hole
//! removes against the volumes measured on Solid Edge 2026.

use super::*;
use crate::backend::modeling::hole::pipe::{
    SUBTYPE_STRAIGHT_PIPE_THREAD, SUBTYPE_TAPERED_PIPE_THREAD, THREAD_SETTING_STANDARD,
    THREAD_SETTING_STRAIGHT_PIPE, THREAD_SETTING_TAPERED_PIPE,
};

/// How far a calculated volume may be from a measured one given to three decimals of a cubic
/// millimetre, in cubic metres.
const MEASURED_TOLERANCE_M3: f64 = 1e-12;
/// Cubic metres per cubic millimetre.
const M3_PER_MM3: f64 = 1e-9;

#[test]
fn the_thread_setting_names_the_family_and_a_pipe_family_has_a_label() {
    for (setting, family, label, words) in [
        (THREAD_SETTING_STANDARD, ThreadFamily::Standard, None, "a standard thread"),
        (
            THREAD_SETTING_STRAIGHT_PIPE,
            ThreadFamily::StraightPipe,
            Some(SUBTYPE_STRAIGHT_PIPE_THREAD),
            "a straight pipe thread",
        ),
        (
            THREAD_SETTING_TAPERED_PIPE,
            ThreadFamily::TaperedPipe,
            Some(SUBTYPE_TAPERED_PIPE_THREAD),
            "a tapered pipe thread",
        ),
    ] {
        assert_eq!(ThreadFamily::from_setting(setting), Some(family));
        assert_eq!(family.setting(), setting);
        assert_eq!(family.pipe_label(), label);
        assert_eq!(family.is_pipe(), label.is_some());
        assert_eq!(family.words(), words);
    }
    assert_eq!(
        (THREAD_SETTING_STANDARD, THREAD_SETTING_STRAIGHT_PIPE, THREAD_SETTING_TAPERED_PIPE),
        (164, 165, 166)
    );
    assert_eq!(SUBTYPE_STRAIGHT_PIPE_THREAD, "Straight Pipe Thread");
    assert_eq!(SUBTYPE_TAPERED_PIPE_THREAD, "Tapered Pipe Thread");
}

#[test]
fn a_thread_setting_that_is_none_of_the_three_names_no_family() {
    for setting in [0, 163, 167, -1] {
        assert_eq!(ThreadFamily::from_setting(setting), None, "{setting}");
    }
}

#[test]
fn only_a_tapered_pipe_family_reads_as_a_tapered_pipe() {
    for (family, expected) in [
        (None, false),
        (Some(ThreadFamily::Standard), false),
        (Some(ThreadFamily::StraightPipe), false),
        (Some(ThreadFamily::TaperedPipe), true),
    ] {
        let read = ThreadRead { family, ..read("1/8-27 NPT", Some(mm(10.287))) };
        assert_eq!(read.is_tapered_pipe(), expected, "{family:?}");
    }
}

#[test]
fn a_thread_stops_short_only_of_a_deeper_hole_with_a_depth() {
    let to = |depth: f64| ThreadDepth::Finite(mm(depth));
    for (depth, extent, expected) in [
        (to(6.0), finite(12.0), true),
        (to(12.0), finite(12.0), false),
        (ThreadDepth::Full, finite(12.0), false),
        (to(6.0), HoleExtent::ThroughAll, false),
        (to(6.0), HoleExtent::ThroughNext, false),
        (ThreadDepth::Full, HoleExtent::ThroughAll, false),
    ] {
        assert_eq!(unc(depth).stops_short(extent), expected, "{depth:?} {extent:?}");
    }
}

#[test]
fn a_cosmetic_pipe_hole_removes_the_cylinder_that_was_measured() {
    // The diameter the hole was cut at (mm), its length (mm) and the volume measured (mm^3).
    for (what, diameter, length, measured) in [
        ("1/8-27 NPSM through 20 mm, at the minor diameter", 9.0932, 20.0, 1298.833),
        ("1/8-27 NPT through 20 mm, at the minor diameter", 9.05764, 20.0, 1288.695),
        ("1/8-27 NPT 12 mm deep, at the minor diameter", 9.05764, 12.0, 773.217),
        ("1/8-27 NPT through 20 mm, at the tap drill diameter", 8.6106, 20.0, 1164.627),
        ("1/8-27 NPT through 20 mm, at the nominal diameter", 10.287, 20.0, 1662.254),
    ] {
        let tapped = HoleShape::tapped(unc(ThreadDepth::Full), HoleExtent::ThroughAll);
        let calculated = tapped.cut_at(mm(diameter)).volume_over(mm(length));
        let off = (calculated - measured * M3_PER_MM3).abs();
        assert!(off <= MEASURED_TOLERANCE_M3, "{what}: {calculated} m^3");
    }
}
