// SPDX-License-Identifier: MIT OR Apache-2.0
//! A counterdrilled hole: a wider flat-bottomed recess at the top that narrows to the hole
//! through a cone, as a step drill leaves it. Its checks and the volume it adds to the hole's
//! cylinder.
//!
//! Measured on Solid Edge 2026: a 6 mm hole 15 mm deep with a recess 11 mm wide and 3 mm deep
//! and a cone of 118 degrees removes 669.617 mm^3: the cylinder, the recess's ring, and below
//! the recess the cone's frustum less the cylinder over the cone's height.

use std::f64::consts::PI;

use super::{HoleShape, check_head_fits, check_size};
use crate::backend::modeling::Units;

/// The cone angle of a counterdrill used when none is given, in degrees: a common drill point.
pub const COUNTERDRILL_ANGLE_DEFAULT_DEG: f64 = 118.0;
/// A counterdrill's cone angle must be below this, in degrees.
pub const COUNTERDRILL_ANGLE_LIMIT_DEG: f64 = 180.0;

/// A counterdrill's sizes: the recess's diameter and depth in metres, and the cone's full
/// angle in degrees.
pub(super) type CounterdrillSizes = (f64, f64, f64);

/// A counterdrill's cone angle must be above 0 and below [`COUNTERDRILL_ANGLE_LIMIT_DEG`].
fn check_angle(angle: f64) -> Result<(), String> {
    if !angle.is_finite() || angle <= 0.0 || angle >= COUNTERDRILL_ANGLE_LIMIT_DEG {
        return Err(format!(
            "`countersink_angle` is {angle} degrees; for a counterdrill give an angle above 0 \
             and below {COUNTERDRILL_ANGLE_LIMIT_DEG} (left out, it is \
             {COUNTERDRILL_ANGLE_DEFAULT_DEG})."
        ));
    }
    Ok(())
}

impl HoleShape {
    /// Check a counterdrill's sizes against the hole: a recess wider than the hole, a depth
    /// and an angle in range, and the recess with its cone ending above the bottom of a hole
    /// that is `finite` deep.
    pub(super) fn check_counterdrill(
        &self,
        (diameter, depth, angle_deg): CounterdrillSizes,
        finite: Option<f64>,
        units: Units,
    ) -> Result<(), String> {
        self.check_wider(diameter, "counterbore_diameter", units)?;
        check_size(depth, "counterbore_depth", units)?;
        check_angle(angle_deg)?;
        let reach = depth + self.countersink_depth(diameter, angle_deg);
        let head = ("The counterdrill (its wide part and its cone)", reach, "smaller sizes for it");
        check_head_fits(head, finite, units)
    }

    /// The volume a counterdrill adds to the cylinder: the recess's ring, and the cone below
    /// it.
    pub(super) fn counterdrill_volume(
        &self,
        (diameter, depth, angle_deg): CounterdrillSizes,
    ) -> f64 {
        let (wide, r) = (diameter / 2.0, self.diameter / 2.0);
        PI * (wide * wide - r * r) * depth + self.cone_volume(diameter, angle_deg)
    }
}
