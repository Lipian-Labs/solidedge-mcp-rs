// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words of `se_hole` for a tapered hole: the end its diameter is at, how much its wall
//! leans, and the diameter the other end comes to.

use crate::backend::modeling::Units;
use crate::backend::modeling::hole::{HoleShape, Taper, in_units};

/// `taper` in words, to follow the hole's diameter: the end the diameter is at, then after a
/// comma the taper, e.g. ` at the bottom, tapering 5 degrees per side`.
pub(super) fn taper_words(taper: Taper) -> String {
    format!(" at the {}, tapering {}", taper.diameter_at.word(), taper.by.words())
}

/// The diameter the other end of a hole of `shape` tapered by `taper` comes to, in brackets
/// after a space, e.g. ` (7.749773 mm at the top)`; empty for a hole without a depth.
pub(super) fn other_end_words(shape: &HoleShape, taper: Taper, units: Units) -> String {
    let Some(other) = shape.taper_other_end(taper) else {
        return String::new();
    };
    format!(" ({} at the {})", in_units(other, units), taper.diameter_at.other().word())
}
