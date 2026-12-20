// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tolerances on the sizes of a hole: two signed deviations on a size, or a fit class on the
//! hole's diameter; with the checks that need no Solid Edge.
//!
//! Measured on Solid Edge 2026:
//!
//! - A tolerance changes nothing in the solid: a 6 mm hole through 20 mm removes 565.487 mm^3
//!   with one as without. The values are stored on the hole data and read back unchanged.
//! - The hole data has one group of tolerance members per size ([`ToleranceGroup`]). A
//!   counterdrill's wide part takes its depth from `HeadClearance`, so its depth tolerance is
//!   that group's.
//! - The fit class "H7" on a 6 mm hole reads back the limits +0.0127 / 0 mm (+0.01524 / 0 on
//!   10 mm; "H8" +0.01778 / 0; "h7" 0 / -0.0127). A shaft class is stored and changes nothing
//!   in the limits. A fit class was measured on the hole's diameter only.
//! - On a tapered hole only a depth tolerance is taken: one on its diameter was not measured.
//! - Solid Edge checks nothing: a class it does not know reads back as an empty name with
//!   limits of 0 and no error, an upper deviation below the lower one is stored as given, and
//!   a counterbore's tolerance is stored on a simple hole. So everything is checked here, and
//!   the class name is read back when the hole is made.

use std::fmt;

use super::{HoleExtent, HoleKind, HoleShape, in_units};
use crate::backend::modeling::Units;
use crate::live::safe_text;

/// What `HoleData.Is...ToleranceApplied` gets: the tolerance is on.
pub const TOLERANCE_APPLIED: i64 = 1;
/// `HoleData...ToleranceType`: the tolerance is a fit class (`seStandardFit_Tolerance`).
pub const TOLERANCE_BY_FIT: i64 = 0;
/// `HoleData...ToleranceType`: the tolerance is two deviations (`seUnit_Tolerance`).
pub const TOLERANCE_BY_UNIT: i64 = 1;
/// The most characters a fit class's name takes.
pub const MAX_CLASS_NAME: usize = 16;
/// The most characters of a refused fit class shown in an error.
const SHOWN_CLASS_NAME: usize = 40;

/// Why a diameter tolerance is refused on a tapped hole.
const DIAMETER_NOT_TAPPED: &str = "`tolerances.diameter` given for a tapped hole, whose diameter \
    comes from its thread `size`; leave it out.";
/// Why a diameter tolerance is refused on a tapered hole.
const DIAMETER_NOT_TAPERED: &str = "`tolerances.diameter` given for a tapered hole, where it was \
    not measured; leave it out (`tolerances.depth` is taken).";
/// Why a depth tolerance is refused on a hole without a depth.
const DEPTH_NEEDS_DEPTH: &str = "`tolerances.depth` is for a hole with a `depth`; leave it out, \
    or give `depth` in place of `through_all` or `through_next`.";

/// The size of a hole a tolerance is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToleranceOf {
    /// The hole's diameter.
    Diameter,
    /// The hole's depth.
    Depth,
    /// The diameter of a counterbore's or counterdrill's wide part.
    CounterboreDiameter,
    /// The depth of a counterbore's or counterdrill's wide part.
    CounterboreDepth,
    /// A countersink's diameter at the surface.
    CountersinkDiameter,
}

/// The group of tolerance members of the hole data that holds one size's tolerance, named by
/// the prefix its members share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToleranceGroup {
    /// `HoleDiameter...`.
    HoleDiameter,
    /// `HoleDepth...`.
    HoleDepth,
    /// `CounterBoreDiameter...`.
    CounterBoreDiameter,
    /// `CounterBoreDepth...`.
    CounterBoreDepth,
    /// `CounterSinkDiameter...`.
    CounterSinkDiameter,
    /// `HeadClearance...`: the depth of a counterdrill's wide part.
    HeadClearance,
}

impl ToleranceOf {
    /// The key of `tolerances` that asks for this tolerance.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Diameter => "diameter",
            Self::Depth => "depth",
            Self::CounterboreDiameter => "counterbore_diameter",
            Self::CounterboreDepth => "counterbore_depth",
            Self::CountersinkDiameter => "countersink_diameter",
        }
    }

    /// The size in words, e.g. `counterbore depth`.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Diameter => "diameter",
            Self::Depth => "depth",
            Self::CounterboreDiameter => "counterbore diameter",
            Self::CounterboreDepth => "counterbore depth",
            Self::CountersinkDiameter => "countersink diameter",
        }
    }

    /// The group of the hole data that holds this tolerance on a hole of `kind`: a
    /// counterdrill's wide part takes its depth from `HeadClearance`.
    #[must_use]
    pub fn group(self, kind: &HoleKind) -> ToleranceGroup {
        let counterdrill = matches!(kind, HoleKind::Counterdrill { .. });
        match self {
            Self::Diameter => ToleranceGroup::HoleDiameter,
            Self::Depth => ToleranceGroup::HoleDepth,
            Self::CounterboreDiameter => ToleranceGroup::CounterBoreDiameter,
            Self::CounterboreDepth if counterdrill => ToleranceGroup::HeadClearance,
            Self::CounterboreDepth => ToleranceGroup::CounterBoreDepth,
            Self::CountersinkDiameter => ToleranceGroup::CounterSinkDiameter,
        }
    }

    /// The size of a hole of `shape` this tolerance is on, in metres.
    ///
    /// # Errors
    ///
    /// A sentence that says why a hole of that kind or extent takes no such tolerance.
    pub fn size(self, shape: &HoleShape) -> Result<f64, String> {
        let kind = &shape.kind;
        let size = match self {
            Self::Diameter if matches!(kind, HoleKind::Tapped(_)) => {
                return Err(DIAMETER_NOT_TAPPED.to_owned());
            }
            Self::Diameter if matches!(kind, HoleKind::Tapered(_)) => {
                return Err(DIAMETER_NOT_TAPERED.to_owned());
            }
            Self::Diameter => Some(shape.diameter),
            Self::Depth => return finite_depth(shape.extent),
            Self::CounterboreDiameter => wide_part(kind).map(|(diameter, _)| diameter),
            Self::CounterboreDepth => wide_part(kind).map(|(_, depth)| depth),
            Self::CountersinkDiameter => match kind {
                HoleKind::Countersink { diameter, .. } => Some(*diameter),
                _ => None,
            },
        };
        size.ok_or_else(|| self.wrong_kind(kind))
    }

    /// Why a hole of `kind` has no size for this tolerance.
    fn wrong_kind(self, kind: &HoleKind) -> String {
        let takes = match self {
            Self::CountersinkDiameter => "a countersink hole",
            Self::Diameter | Self::Depth | Self::CounterboreDiameter | Self::CounterboreDepth => {
                "a counterbore or counterdrill hole"
            }
        };
        format!(
            "`tolerances.{}` given for a {} hole; it is for {takes}. Leave it out, or change \
             `kind`.",
            self.key(),
            kind.label()
        )
    }
}

/// The depth of a hole of `extent`, or why a hole without one takes no depth tolerance.
fn finite_depth(extent: HoleExtent) -> Result<f64, String> {
    match extent {
        HoleExtent::Finite { depth, .. } => Ok(depth),
        HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. } => {
            Err(DEPTH_NEEDS_DEPTH.to_owned())
        }
    }
}

/// The diameter and the depth of the wide part of a counterbore or counterdrill.
fn wide_part(kind: &HoleKind) -> Option<(f64, f64)> {
    match kind {
        HoleKind::Counterbore { diameter, depth }
        | HoleKind::Counterdrill { diameter, depth, .. } => Some((*diameter, *depth)),
        _ => None,
    }
}

/// A signed deviation in `units` without the unit, at most six decimals: `+0.1`, `-0.05`, `0`.
#[must_use]
pub fn deviation_number(metres: f64, units: Units) -> String {
    let text = format!("{:+.6}", metres / units.metres());
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "+0" | "-0" => "0".to_owned(),
        other => other.to_owned(),
    }
}

/// Two signed deviations from a size, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Deviations {
    /// How far above the size the largest allowed size lies; negative when it lies below.
    pub upper: f64,
    /// How far above the size the smallest allowed size lies; negative when it lies below.
    pub lower: f64,
}

impl Deviations {
    /// Both deviations in `units`, e.g. `+0.1 / -0.05 mm`.
    #[must_use]
    pub fn words(self, units: Units) -> String {
        let upper = deviation_number(self.upper, units);
        let lower = deviation_number(self.lower, units);
        format!("{upper} / {lower} {}", units.label())
    }

    /// Both must be numbers, the upper one not below the lower one, not both zero, and each
    /// smaller than `size`, the size they belong to; `of` and `units` are for the error text.
    fn check(self, of: ToleranceOf, size: f64, units: Units) -> Result<(), String> {
        let key = of.key();
        let (upper, lower) = (self.upper, self.lower);
        if !upper.is_finite() || !lower.is_finite() {
            return Err(format!(
                "`tolerances.{key}` has a deviation that is not a number; give `upper` and \
                 `lower` as lengths, e.g. 0.1 and -0.05."
            ));
        }
        if upper < lower {
            return Err(format!(
                "`tolerances.{key}.upper` is {}, below `lower` ({}); give `upper` at or above \
                 `lower`.",
                deviation_number(upper, units),
                deviation_number(lower, units)
            ));
        }
        if upper == 0.0 && lower == 0.0 {
            return Err(format!(
                "`tolerances.{key}` has `upper` and `lower` both 0, which is no tolerance; give \
                 at least one deviation, or leave it out."
            ));
        }
        for (side, deviation) in [("upper", upper), ("lower", lower)] {
            if deviation.abs() >= size {
                return Err(format!(
                    "`tolerances.{key}.{side}` is {} {}, not smaller than the {} it belongs to \
                     ({}); give a deviation smaller than that size.",
                    deviation_number(deviation, units),
                    units.label(),
                    of.words(),
                    in_units(size, units)
                ));
            }
        }
        Ok(())
    }
}

/// The name of a fit class, e.g. `H7`: 1 to [`MAX_CLASS_NAME`] ASCII letters and digits, held
/// in place so that a hole's options stay plain data that is copied.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ClassName {
    /// The name's bytes, then zeros.
    bytes: [u8; MAX_CLASS_NAME],
    /// How many of the bytes are the name.
    length: usize,
}

impl ClassName {
    /// The name in `text`, trimmed; `what` is the argument, for the error text.
    ///
    /// # Errors
    ///
    /// A sentence that says what was given and what to give: for an empty name, one longer
    /// than [`MAX_CLASS_NAME`], and one with anything but ASCII letters and digits.
    pub fn parse(text: &str, what: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(format!(
                "`{what}` is empty; give a fit class such as \"H7\", or leave it out."
            ));
        }
        let characters = text.chars().count();
        if characters > MAX_CLASS_NAME {
            return Err(format!(
                "`{what}` has {characters} characters; a fit class has at most \
                 {MAX_CLASS_NAME}, e.g. \"H7\"."
            ));
        }
        if !text.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(format!(
                "`{what}` is \"{}\"; a fit class holds only letters and digits, e.g. \"H7\".",
                safe_text(text, SHOWN_CLASS_NAME)
            ));
        }
        let mut bytes = [0_u8; MAX_CLASS_NAME];
        for (slot, byte) in bytes.iter_mut().zip(text.bytes()) {
            *slot = byte;
        }
        Ok(Self { bytes, length: text.len() })
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        let name = self.bytes.get(..self.length);
        name.and_then(|bytes| std::str::from_utf8(bytes).ok()).unwrap_or_default()
    }
}

impl fmt::Debug for ClassName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ClassName({:?})", self.as_str())
    }
}

impl fmt::Display for ClassName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A fit on the hole's diameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fit {
    /// The hole's class, e.g. `H7`: it sets the limits.
    pub hole: ClassName,
    /// The class of the shaft that goes into the hole, e.g. `g6`: stored, it changes nothing
    /// in the limits.
    pub shaft: Option<ClassName>,
}

/// A tolerance on one size of a hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tolerance {
    /// Two signed deviations.
    Unit(Deviations),
    /// A fit class; on the hole's diameter only.
    Fit(Fit),
}

/// The limits Solid Edge gives for a fit class on the hole's diameter, read back from the hole
/// data, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitRead {
    /// The upper deviation; `None` when it was not answered.
    pub upper: Option<f64>,
    /// The lower deviation; `None` when it was not answered.
    pub lower: Option<f64>,
}

impl FitRead {
    /// Both limits as [`Deviations`], when both were answered.
    #[must_use]
    pub fn limits(self) -> Option<Deviations> {
        Some(Deviations { upper: self.upper?, lower: self.lower? })
    }
}

/// The tolerances of every hole of one call; none by default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tolerances {
    /// On the hole's diameter: deviations or a fit class.
    pub diameter: Option<Tolerance>,
    /// On the hole's depth.
    pub depth: Option<Deviations>,
    /// On the diameter of a counterbore's or counterdrill's wide part.
    pub counterbore_diameter: Option<Deviations>,
    /// On the depth of a counterbore's or counterdrill's wide part.
    pub counterbore_depth: Option<Deviations>,
    /// On a countersink's diameter.
    pub countersink_diameter: Option<Deviations>,
}

impl Tolerances {
    /// The tolerances asked for, in the order diameter, depth, counterbore diameter,
    /// counterbore depth, countersink diameter.
    pub fn given(&self) -> impl Iterator<Item = (ToleranceOf, Tolerance)> {
        let unit = |deviations: Option<Deviations>| deviations.map(Tolerance::Unit);
        [
            (ToleranceOf::Diameter, self.diameter),
            (ToleranceOf::Depth, unit(self.depth)),
            (ToleranceOf::CounterboreDiameter, unit(self.counterbore_diameter)),
            (ToleranceOf::CounterboreDepth, unit(self.counterbore_depth)),
            (ToleranceOf::CountersinkDiameter, unit(self.countersink_diameter)),
        ]
        .into_iter()
        .filter_map(|(of, tolerance)| tolerance.map(|tolerance| (of, tolerance)))
    }

    /// Whether no tolerance is asked for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.given().next().is_none()
    }

    /// The fit asked for on the hole's diameter.
    #[must_use]
    pub fn fit(&self) -> Option<Fit> {
        match self.diameter {
            Some(Tolerance::Fit(fit)) => Some(fit),
            Some(Tolerance::Unit(_)) | None => None,
        }
    }

    /// Check the tolerances against a hole of `shape`: each must be on a size that hole has,
    /// and its deviations in order; `units` is only for the error text.
    ///
    /// # Errors
    ///
    /// A sentence that names the key and says what to give.
    pub fn check(&self, shape: &HoleShape, units: Units) -> Result<(), String> {
        for (of, tolerance) in self.given() {
            let size = of.size(shape)?;
            if let Tolerance::Unit(deviations) = tolerance {
                deviations.check(of, size, units)?;
            }
        }
        Ok(())
    }
}
