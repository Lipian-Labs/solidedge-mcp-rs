// SPDX-License-Identifier: MIT OR Apache-2.0
//! A tapered hole: a hole whose wall leans, so it is a cone frustum and not a cylinder. Its
//! checks and the volume it removes.
//!
//! Measured on Solid Edge 2026:
//!
//! - The hole data has no hole type for it (the types are 33 to 36 only; asking for 38 gives
//!   a counterdrill without an error). A tapered hole is a regular hole (33) with the
//!   treatment 38, as a tapped hole is one with the treatment 37.
//! - The taper is an angle in degrees between the wall and the axis (per side), or a ratio:
//!   the change of the radius per unit of depth (0.1 is 1 mm of radius per 10 mm of depth).
//! - The hole's diameter is at the bottom (Solid Edge's own choice; the hole widens upwards)
//!   or at the top, on the plane (the hole narrows downwards).
//! - A 6 mm hole 10 mm deep removes, in mm^3: at 5 degrees 208.303 with the diameter at the
//!   top and 373.215 at the bottom; at 2 degrees at the top 251.108; at 10 degrees 149.118 at
//!   the top and 481.486 at the bottom; at a ratio of 0.1 198.968 at the top and 387.463 at
//!   the bottom; at a ratio of 0.05 at the bottom 332.485. Each is the cone frustum
//!   `pi * depth / 3 * (R^2 + R * r + r^2)`. With a V bottom of 118 degrees, 5 degrees at the
//!   bottom removes 390.204: the frustum and the cone of a plain hole's V bottom.
//! - Through all does not work (it removes nothing, or far too much), so a depth is needed.
//! - A taper that closes before the depth (20 degrees at the top, 10 mm deep) removes nothing
//!   and raises no error, so it is refused here.
//! - A V bottom was measured with the diameter at the bottom only.

use std::f64::consts::PI;

use super::{HoleExtent, HoleShape, in_units};
use crate::backend::modeling::{MAX_COORDINATE_M, TOLERANCE_M, Units};

/// `HoleData.TreatmentType`: the hole is tapered (`igTaperedHole`).
pub const TREATMENT_TAPERED: i64 = 38;
/// `HoleData.TaperMethod`: the taper is an angle (`igTaperByAngle`).
pub const TAPER_BY_ANGLE: i64 = 45;
/// `HoleData.TaperMethod`: the taper is a ratio (`igTaperByRatio`).
pub const TAPER_BY_RATIO: i64 = 46;
/// `HoleData.TaperDimType`: the hole's diameter is at the top (`igTaperDimAtTop`).
pub const TAPER_DIM_AT_TOP: i64 = 147;
/// `HoleData.TaperDimType`: the hole's diameter is at the bottom (`igTaperDimAtBottom`).
pub const TAPER_DIM_AT_BOTTOM: i64 = 148;
/// A taper's angle must be below this, in degrees.
pub const TAPER_ANGLE_LIMIT_DEG: f64 = 90.0;

/// Why a tapered hole without a depth is refused.
const NEEDS_DEPTH: &str = "A tapered hole needs a `depth`: Solid Edge does not make one with \
    `through_all` or `through_next`. Give `depth` in place of it.";
/// Why a V bottom is refused with the diameter at the top.
const V_NEEDS_BOTTOM: &str = "`bottom_angle` given for a tapered hole with `diameter_at` \"top\", \
    where it was not measured; leave it out, or give `diameter_at` \"bottom\".";

/// How much a tapered hole's wall leans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TaperBy {
    /// The angle between the wall and the hole's axis (per side), in degrees.
    Angle(f64),
    /// The change of the radius per unit of depth.
    Ratio(f64),
}

impl TaperBy {
    /// The number `HoleData.TaperMethod` gets.
    #[must_use]
    pub fn method(self) -> i64 {
        match self {
            Self::Angle(_) => TAPER_BY_ANGLE,
            Self::Ratio(_) => TAPER_BY_RATIO,
        }
    }

    /// The number `HoleData.Taper` gets: the angle in degrees, or the ratio.
    #[must_use]
    pub fn value(self) -> f64 {
        match self {
            Self::Angle(value) | Self::Ratio(value) => value,
        }
    }

    /// The change of the radius per unit of depth.
    #[must_use]
    pub fn slope(self) -> f64 {
        match self {
            Self::Angle(degrees) => degrees.to_radians().tan(),
            Self::Ratio(ratio) => ratio,
        }
    }

    /// The taper in words, e.g. `5 degrees per side` or `0.1 of radius per unit of depth`.
    #[must_use]
    pub fn words(self) -> String {
        match self {
            Self::Angle(degrees) => format!("{degrees} degrees per side"),
            Self::Ratio(ratio) => format!("{ratio} of radius per unit of depth"),
        }
    }

    /// An angle must be above 0 and below [`TAPER_ANGLE_LIMIT_DEG`], a ratio above zero.
    fn check(self) -> Result<(), String> {
        match self {
            Self::Angle(a) if !a.is_finite() || a <= 0.0 || a >= TAPER_ANGLE_LIMIT_DEG => {
                Err(format!(
                    "`taper.angle` is {a} degrees; give the angle between the hole's wall and \
                     its axis, above 0 and below {TAPER_ANGLE_LIMIT_DEG}."
                ))
            }
            Self::Ratio(r) if !r.is_finite() || r <= 0.0 => Err(format!(
                "`taper.ratio` is {r}; give a number above zero: the change of the radius per \
                 unit of depth (0.1 is 1 mm of radius per 10 mm of depth)."
            )),
            Self::Angle(_) | Self::Ratio(_) => Ok(()),
        }
    }
}

/// The end of a tapered hole its diameter is given at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiameterAt {
    /// The bottom, as Solid Edge does when nothing is asked: the hole widens upwards.
    #[default]
    Bottom,
    /// The top, on the plane: the hole narrows downwards.
    Top,
}

impl DiameterAt {
    /// The number `HoleData.TaperDimType` gets.
    #[must_use]
    pub fn constant(self) -> i64 {
        match self {
            Self::Bottom => TAPER_DIM_AT_BOTTOM,
            Self::Top => TAPER_DIM_AT_TOP,
        }
    }

    /// `bottom` or `top`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
        }
    }

    /// The other end.
    #[must_use]
    pub fn other(self) -> Self {
        match self {
            Self::Bottom => Self::Top,
            Self::Top => Self::Bottom,
        }
    }
}

/// The taper of a tapered hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Taper {
    /// How much the wall leans.
    pub by: TaperBy,
    /// The end the hole's diameter is given at.
    pub diameter_at: DiameterAt,
}

impl Taper {
    /// The diameter at the other end of a hole of `diameter` that is `depth` deep: smaller at
    /// the bottom when the diameter is at the top, larger at the top when it is at the bottom.
    /// Below zero when the taper closes before the depth.
    #[must_use]
    pub fn other_diameter(self, diameter: f64, depth: f64) -> f64 {
        let change = 2.0 * depth * self.by.slope();
        match self.diameter_at {
            DiameterAt::Bottom => diameter + change,
            DiameterAt::Top => diameter - change,
        }
    }

    /// The volume a hole of `diameter` that is `depth` deep removes from solid material, in
    /// cubic metres: a cone frustum between its two ends.
    #[must_use]
    pub fn volume(self, diameter: f64, depth: f64) -> f64 {
        let (given, other) = (diameter / 2.0, self.other_diameter(diameter, depth) / 2.0);
        PI * depth * (given * given + given * other + other * other) / 3.0
    }
}

impl HoleShape {
    /// The diameter at the other end of this hole tapered by `taper`; `None` for a hole
    /// without a depth.
    #[must_use]
    pub fn taper_other_end(&self, taper: Taper) -> Option<f64> {
        match self.extent {
            HoleExtent::Finite { depth, .. } => Some(taper.other_diameter(self.diameter, depth)),
            HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. } => None,
        }
    }

    /// Check a tapered hole: it needs a depth, a taper in range, a V bottom only with the
    /// diameter at the bottom, and its other end must stay open and within range.
    pub(super) fn check_taper(&self, taper: Taper, units: Units) -> Result<(), String> {
        let HoleExtent::Finite { depth, bottom_angle_deg } = self.extent else {
            return Err(NEEDS_DEPTH.to_owned());
        };
        taper.by.check()?;
        if bottom_angle_deg.is_some() && taper.diameter_at == DiameterAt::Top {
            return Err(V_NEEDS_BOTTOM.to_owned());
        }
        let other = taper.other_diameter(self.diameter, depth);
        match taper.diameter_at {
            DiameterAt::Top if other / 2.0 <= TOLERANCE_M => Err(format!(
                "The taper closes before the hole's `depth` ({}): a hole of diameter {} at the \
                 top that tapers {} closes at a depth of {}. Give a smaller `depth`, a smaller \
                 `taper` or a larger `diameter`.",
                in_units(depth, units),
                in_units(self.diameter, units),
                taper.by.words(),
                in_units(self.diameter / 2.0 / taper.by.slope(), units)
            )),
            DiameterAt::Bottom if !other.is_finite() || other > MAX_COORDINATE_M => Err(format!(
                "The taper widens the hole to {} at the top, beyond {MAX_COORDINATE_M} m; give \
                 a smaller `taper` or `depth`.",
                in_units(other, units)
            )),
            DiameterAt::Top | DiameterAt::Bottom => Ok(()),
        }
    }
}
