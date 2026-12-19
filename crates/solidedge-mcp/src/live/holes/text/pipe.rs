// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words of `se_hole` for a pipe thread size: its family and the table data its hole data
//! read back, at the end of the thread line, and why a tapered pipe hole whose thread is
//! shorter than the hole has no calculated volume.
//!
//! A standard thread, and one whose family was not read, add nothing: their thread line stays
//! as it was. The table data is given in the call's units; a length or height that reads zero
//! (a straight pipe size) and an offset of zero are left out. The taper angle is read in
//! radians and given in degrees, for a tapered pipe size only: Solid Edge reads the same angle
//! for every thread.

use super::quoted;
use crate::backend::modeling::Units;
use crate::backend::modeling::hole::pipe::THREAD_LOCATION_INSIDE;
use crate::backend::modeling::hole::{
    HoleKind, HoleSpec, PipeRead, ThreadFamily, ThreadRead, in_units,
};

/// Why a tapered pipe hole whose thread is shorter than the hole has no calculated volume.
pub(super) const WIDER_BELOW: &str = "Solid Edge cuts this hole wider than the cylinder below \
    the thread (a tapered pipe thread with a `thread_depth` shorter than the hole), so no volume \
    is calculated to compare with.";
/// What follows a tapered pipe size's table data.
const TAPERED_NOTE: &str = " (table data: the hole is cut as a cylinder)";
/// What follows a straight pipe size's table data.
const STRAIGHT_NOTE: &str = " (table data)";
/// The most decimals an angle in degrees is given with.
const ANGLE_DECIMALS: usize = 6;

/// Whether a hole of `spec` whose thread read back as `read` is cut wider than the cylinder
/// below its thread: a tapered pipe size with a thread shorter than the hole. The calculated
/// cylinder is then not what the hole removes.
pub(super) fn cut_wider(spec: &HoleSpec, read: &ThreadRead) -> bool {
    let HoleKind::Tapped(thread) = &spec.shape.kind else {
        return false;
    };
    read.is_tapered_pipe() && thread.stops_short(spec.shape.extent)
}

/// A length that reads above zero.
fn positive(metres: Option<f64>) -> Option<f64> {
    metres.filter(|m| m.is_finite() && *m > 0.0)
}

/// An angle read in radians, in degrees with at most [`ANGLE_DECIMALS`] decimals, e.g. `2.5`.
fn degrees(radians: f64) -> String {
    let text = format!("{:.*}", ANGLE_DECIMALS, radians.to_degrees());
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The effective thread length outside and inside in words; `None` when both read zero or
/// were not answered.
fn length_words(pipe: &PipeRead, units: Units) -> Option<String> {
    let outside = positive(pipe.outside_length).map(|m| format!("{} outside", in_units(m, units)));
    let inside = positive(pipe.inside_length).map(|m| format!("{} inside", in_units(m, units)));
    let both: Vec<String> = outside.into_iter().chain(inside).collect();
    if both.is_empty() {
        return None;
    }
    Some(format!("effective thread length {}", both.join(" and ")))
}

/// What the external diameter of a `family` size is: the pipe's outside diameter was measured
/// for a tapered pipe size only.
fn diameter_label(family: ThreadFamily) -> &'static str {
    match family {
        ThreadFamily::TaperedPipe => "pipe outside diameter",
        ThreadFamily::Standard | ThreadFamily::StraightPipe => "external diameter",
    }
}

/// The table data of `pipe` in words, one item each, in `units`.
fn items(family: ThreadFamily, pipe: &PipeRead, units: Units) -> Vec<String> {
    let mut all = Vec::new();
    let described = pipe.description.as_deref().map(str::trim).filter(|d| !d.is_empty());
    if let Some(description) = described {
        all.push(format!("internal thread description {}", quoted(description)));
    }
    if let Some(diameter) = positive(pipe.external_diameter) {
        all.push(format!("{} {}", diameter_label(family), in_units(diameter, units)));
    }
    all.extend(length_words(pipe, units));
    if let Some(height) = positive(pipe.height) {
        all.push(format!("thread height {}", in_units(height, units)));
    }
    if let Some(offset) = pipe.offset.filter(|o| o.is_finite() && *o != 0.0) {
        all.push(format!("thread offset {}", in_units(offset, units)));
    }
    if let Some(location) = pipe.location.filter(|l| *l != THREAD_LOCATION_INSIDE) {
        all.push(format!("thread location {location}"));
    }
    let taper = pipe.taper_angle_rad.filter(|a| a.is_finite());
    if let (ThreadFamily::TaperedPipe, Some(angle)) = (family, taper) {
        all.push(format!("thread taper {} degrees per side", degrees(angle)));
    }
    all
}

/// What the thread line says about a pipe size, after a semicolon: its family, that it is an
/// internal thread, and its table data, e.g. `; a tapered pipe thread, an internal thread:
/// pipe outside diameter 10.287 mm, thread taper 2.5 degrees per side (table data: the hole
/// is cut as a cylinder)`. Empty for a standard thread and for a family that was not read.
pub(super) fn pipe_words(read: &ThreadRead, units: Units) -> String {
    let Some(family) = read.family.filter(|family| family.is_pipe()) else {
        return String::new();
    };
    let none = PipeRead::default();
    let pipe = read.pipe.as_ref().unwrap_or(&none);
    let internal = match pipe.location {
        Some(THREAD_LOCATION_INSIDE) => ", an internal thread",
        _ => "",
    };
    let items = items(family, pipe, units);
    let data = if items.is_empty() { String::new() } else { format!(": {}", items.join(", ")) };
    let note = match family {
        ThreadFamily::TaperedPipe => TAPERED_NOTE,
        ThreadFamily::Standard | ThreadFamily::StraightPipe => STRAIGHT_NOTE,
    };
    format!("; {}{internal}{data}{note}", family.words())
}
