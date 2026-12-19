// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words of `se_hole` for what a hole takes beside its kind and extent: its chamfers, what
//! its depth is measured to, the diameter a tapped hole is cut at and a modelled thread's
//! clearance, and what they mean for the calculated volume.
//!
//! A chamfer removes more than the calculated plain hole (1 mm at 45 degrees on a 6 mm hole
//! measured 10.472 mm^3 more), so the calculated volume is then a least amount, as for a
//! modelled thread: only a removal below it is said.

use std::fmt::Write as _;

use super::{MODELLED_MORE, read_words};
use crate::backend::modeling::Units;
use crate::backend::modeling::hole::{
    CutDiameter, DepthTo, HoleOptions, HoleSpec, ThreadRead, in_units,
};

/// What a chamfer removes beside the calculated volume.
const CHAMFER_MORE: &str = "A chamfer removes more than that, so only a removal below it is \
    reported.";
/// What a modelled thread and a chamfer remove beside the calculated volume.
const BOTH_MORE: &str = "The modelled thread and a chamfer remove more than that, so only a \
    removal below it is reported.";

/// The options of `spec` in words, each after a comma; empty for a hole without options.
pub(super) fn option_words(spec: &HoleSpec) -> String {
    let options = &spec.options;
    let mut out = String::new();
    for (at, chamfer) in options.chamfers() {
        let setback = in_units(chamfer.setback, spec.units);
        let _ = write!(out, ", {} chamfer {setback} at {} degrees", at.word(), chamfer.angle_deg);
    }
    match options.depth_to {
        Some(DepthTo::Flat) => out.push_str(", the depth measured to where the V bottom starts"),
        Some(DepthTo::Tip) => out.push_str(", the depth measured to the tip of the V bottom"),
        None => {}
    }
    if let Some(cut) = options.cut_diameter {
        let _ = write!(out, ", cut at the {} diameter", cut.word());
    }
    if let Some(clearance) = options.thread_clearance {
        let _ = write!(out, ", thread clearance {}", in_units(clearance, spec.units));
    }
    out
}

/// Why a hole of `spec` removes more than its calculated volume, if it does: a modelled
/// thread, a chamfer, or both.
pub(super) fn more_words(spec: &HoleSpec) -> Option<&'static str> {
    match (spec.shape.models_thread(), spec.options.has_chamfer()) {
        (true, true) => Some(BOTH_MORE),
        (true, false) => Some(MODELLED_MORE),
        (false, true) => Some(CHAMFER_MORE),
        (false, false) => None,
    }
}

/// Why a tapped hole has no calculated volume before it is made: the diameter it is cut at
/// is not known yet.
pub(super) fn not_yet_words(cut: CutDiameter) -> String {
    format!(
        "A tapped hole is cut at its thread's {} diameter, which Solid Edge gives when the hole \
         is made, so no volume is calculated yet.",
        cut.word()
    )
}

/// Why a tapped hole whose cut diameter was not read has no calculated volume.
pub(super) fn not_read_words(cut: CutDiameter) -> String {
    format!(
        "The thread's {} diameter could not be read, so no volume is calculated to compare with.",
        cut.word()
    )
}

/// The part of the thread line about the minor diameter and the diameter the hole is cut at:
/// a modelled thread with its clearance, or the cut diameter as asked.
pub(super) fn cut_words(options: &HoleOptions, read: &ThreadRead, units: Units) -> String {
    let minor = read_words(read.minor, units);
    if read.physical {
        let clearance = options
            .thread_clearance
            .map(|c| format!(" with a clearance of {}", in_units(c, units)))
            .unwrap_or_default();
        return format!(
            "minor diameter {minor}, the thread modelled in the solid (a physical \
             thread){clearance}"
        );
    }
    match options.cut() {
        CutDiameter::Minor => format!("cut at the minor diameter {minor}"),
        other => format!(
            "minor diameter {minor}, cut at the {} diameter {}",
            other.word(),
            read_words(other.of(read), units)
        ),
    }
}
