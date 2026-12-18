// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_hole` and the checks that need no Solid Edge.
//!
//! A hole is a hole feature, not a circle cut through the part, so its kind and sizes stay
//! editable. One call places one kind of hole at up to [`MAX_HOLES`] centres on a base
//! reference plane. Each centre becomes its own feature with its own profile and hole data
//! (measured on Solid Edge 2026: a profile with several centres gives one hole only, and two
//! holes sharing one hole data share its depth).
//!
//! A hole that meets no material raises no error in Solid Edge: the feature is added with a
//! failed status and removes nothing. So the body's volume is read before the call and after
//! every hole, and compared with the volume a hole of that shape removes from solid material
//! ([`HoleShape::volume`]).

use std::f64::consts::PI;

use super::geometry::check_point;
use super::{DocId, MAX_COORDINATE_M, Point, Side, TOLERANCE_M, Units, VolumeAccuracy};
use crate::backend::features::FeatureStatus;

/// The most centres one call takes.
pub const MAX_HOLES: usize = 16;
/// The hole type number `HoleDataCollection.Add` gets for a simple hole.
pub const HOLE_TYPE_SIMPLE: i64 = 33;
/// The hole type number of a counterbored hole.
pub const HOLE_TYPE_COUNTERBORE: i64 = 34;
/// The hole type number of a countersunk hole.
pub const HOLE_TYPE_COUNTERSINK: i64 = 35;
/// The countersink angle used when none is given, in degrees.
pub const COUNTERSINK_ANGLE_DEFAULT_DEG: f64 = 82.0;
/// The smallest countersink angle taken, in degrees.
pub const COUNTERSINK_ANGLE_MIN_DEG: f64 = 60.0;
/// The largest countersink angle taken, in degrees.
pub const COUNTERSINK_ANGLE_MAX_DEG: f64 = 120.0;
/// A V bottom's angle must be below this, in degrees.
pub const BOTTOM_ANGLE_LIMIT_DEG: f64 = 180.0;
/// The share of the calculated volume a hole may fall short of before it is reported as
/// having only partly met material: far above the rounding of a recomputed volume.
pub const HOLE_VOLUME_TOLERANCE: f64 = 1e-6;

/// Why a symmetric hole is refused.
const ONE_SIDE: &str = "A hole goes into one side of its plane: give `side` \"right\" or \"left\".";

/// The kind of a hole, with the sizes only that kind has (metres, degrees).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoleKind {
    /// A plain cylinder.
    Simple,
    /// A wider flat-bottomed recess at the top.
    Counterbore {
        /// The recess's diameter, larger than the hole's.
        diameter: f64,
        /// The recess's depth.
        depth: f64,
    },
    /// A cone at the top.
    Countersink {
        /// The cone's diameter at the surface, larger than the hole's.
        diameter: f64,
        /// The cone's full angle, in degrees.
        angle_deg: f64,
    },
}

impl HoleKind {
    /// The hole type number `HoleDataCollection.Add` gets.
    #[must_use]
    pub fn type_number(self) -> i64 {
        match self {
            Self::Simple => HOLE_TYPE_SIMPLE,
            Self::Counterbore { .. } => HOLE_TYPE_COUNTERBORE,
            Self::Countersink { .. } => HOLE_TYPE_COUNTERSINK,
        }
    }

    /// `simple`, `counterbore` or `countersink`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Counterbore { .. } => "counterbore",
            Self::Countersink { .. } => "countersink",
        }
    }
}

/// How far a hole goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoleExtent {
    /// A depth from the plane, in metres. It includes a counterbore; with a V bottom it is
    /// measured to where the cone starts.
    Finite {
        /// The depth, positive.
        depth: f64,
        /// The full angle of a V bottom in degrees; `None` is a flat bottom.
        bottom_angle_deg: Option<f64>,
    },
    /// Through the whole body.
    ThroughAll,
}

/// The shape every hole of one call has, in metres and degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoleShape {
    /// The hole's diameter.
    pub diameter: f64,
    /// Its kind.
    pub kind: HoleKind,
    /// Its depth, or through all.
    pub extent: HoleExtent,
}

/// `metres` in `units`, at most six decimals, e.g. `6.35 mm`.
#[must_use]
pub fn in_units(metres: f64, units: Units) -> String {
    let text = format!("{:.6}", metres / units.metres());
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} {}", units.label())
}

/// A length argument checked again in metres: finite, above the tolerance, within range.
fn check_size(metres: f64, what: &str, units: Units) -> Result<(), String> {
    if !metres.is_finite() || metres <= TOLERANCE_M || metres > MAX_COORDINATE_M {
        return Err(format!(
            "`{what}` is {}; give a length above zero and at most {MAX_COORDINATE_M} m.",
            in_units(metres, units)
        ));
    }
    Ok(())
}

impl HoleShape {
    /// The largest diameter of the hole: the counterbore's or countersink's, or its own.
    #[must_use]
    pub fn widest(&self) -> f64 {
        match self.kind {
            HoleKind::Simple => self.diameter,
            HoleKind::Counterbore { diameter, .. } | HoleKind::Countersink { diameter, .. } => {
                diameter.max(self.diameter)
            }
        }
    }

    /// The depth of the countersink's cone, from the surface to where it meets the hole.
    fn countersink_depth(&self, diameter: f64, angle_deg: f64) -> f64 {
        (diameter - self.diameter) / 2.0 / (angle_deg.to_radians() / 2.0).tan()
    }

    /// Check the sizes against each other; `units` is only for the error text.
    ///
    /// # Errors
    ///
    /// A sentence that says what was given and what to give.
    pub fn check(&self, units: Units) -> Result<(), String> {
        check_size(self.diameter, "diameter", units)?;
        let finite = match self.extent {
            HoleExtent::Finite { depth, bottom_angle_deg } => {
                check_size(depth, "depth", units)?;
                check_bottom_angle(bottom_angle_deg)?;
                Some(depth)
            }
            HoleExtent::ThroughAll => None,
        };
        match self.kind {
            HoleKind::Simple => Ok(()),
            HoleKind::Counterbore { diameter, depth } => {
                self.check_wider(diameter, "counterbore_diameter", units)?;
                check_size(depth, "counterbore_depth", units)?;
                let head = ("The counterbore", depth, "a smaller `counterbore_depth`");
                check_head_fits(head, finite, units)
            }
            HoleKind::Countersink { diameter, angle_deg } => {
                self.check_wider(diameter, "countersink_diameter", units)?;
                check_countersink_angle(angle_deg)?;
                let cone = self.countersink_depth(diameter, angle_deg);
                let head = ("The countersink's cone", cone, "a smaller `countersink_diameter`");
                check_head_fits(head, finite, units)
            }
        }
    }

    /// A counterbore or countersink diameter must be larger than the hole's.
    fn check_wider(&self, diameter: f64, what: &str, units: Units) -> Result<(), String> {
        check_size(diameter, what, units)?;
        if diameter <= self.diameter + TOLERANCE_M {
            return Err(format!(
                "`{what}` is {}, not larger than `diameter` ({}); give one larger than the \
                 hole, or use `kind` \"simple\".",
                in_units(diameter, units),
                in_units(self.diameter, units)
            ));
        }
        Ok(())
    }

    /// The volume the counterbore's ring or the countersink's cone adds to the cylinder.
    fn head_volume(&self) -> f64 {
        let r = self.diameter / 2.0;
        match self.kind {
            HoleKind::Simple => 0.0,
            HoleKind::Counterbore { diameter, depth } => {
                let wide = diameter / 2.0;
                PI * (wide * wide - r * r) * depth
            }
            HoleKind::Countersink { diameter, angle_deg } => {
                // A cone frustum from the wide radius down to the hole's, less the cylinder
                // already counted over the same height.
                let wide = diameter / 2.0;
                let height = self.countersink_depth(diameter, angle_deg);
                PI * height * (wide * wide + wide * r - 2.0 * r * r) / 3.0
            }
        }
    }

    /// The volume of a V bottom's cone below the hole's depth; zero for a flat bottom.
    fn bottom_volume(&self) -> f64 {
        let HoleExtent::Finite { bottom_angle_deg: Some(angle), .. } = self.extent else {
            return 0.0;
        };
        let r = self.diameter / 2.0;
        PI * r * r * r / (3.0 * (angle.to_radians() / 2.0).tan())
    }

    /// The volume a hole of this shape removes from solid material when its cylinder is
    /// `length` long from the plane, in cubic metres: the cylinder, plus the counterbore's
    /// ring or the countersink's cone frustum, plus a V bottom's cone.
    #[must_use]
    pub fn volume_over(&self, length: f64) -> f64 {
        let r = self.diameter / 2.0;
        PI * r * r * length + self.head_volume() + self.bottom_volume()
    }

    /// [`HoleShape::volume_over`] the hole's own depth; `None` for a through-all hole, whose
    /// length is the part's and not known here.
    #[must_use]
    pub fn volume(&self) -> Option<f64> {
        match self.extent {
            HoleExtent::Finite { depth, .. } => Some(self.volume_over(depth)),
            HoleExtent::ThroughAll => None,
        }
    }
}

/// A V bottom's angle must be above 0 and below [`BOTTOM_ANGLE_LIMIT_DEG`].
fn check_bottom_angle(angle: Option<f64>) -> Result<(), String> {
    match angle {
        Some(a) if !a.is_finite() || a <= 0.0 || a >= BOTTOM_ANGLE_LIMIT_DEG => Err(format!(
            "`bottom_angle` is {a} degrees; give an angle above 0 and below \
             {BOTTOM_ANGLE_LIMIT_DEG} (118 is a common drill point), or leave it out for a \
             flat bottom."
        )),
        _ => Ok(()),
    }
}

/// A countersink's angle must be within the range taken.
fn check_countersink_angle(angle: f64) -> Result<(), String> {
    if !angle.is_finite()
        || !(COUNTERSINK_ANGLE_MIN_DEG..=COUNTERSINK_ANGLE_MAX_DEG).contains(&angle)
    {
        return Err(format!(
            "`countersink_angle` is {angle} degrees; give an angle from \
             {COUNTERSINK_ANGLE_MIN_DEG} to {COUNTERSINK_ANGLE_MAX_DEG} (82 and 90 are common)."
        ));
    }
    Ok(())
}

/// A counterbore or countersink must end above the bottom of a finite hole. `head` is what
/// it is called, its depth, and what else to give.
fn check_head_fits(
    (subject, head, other): (&str, f64, &str),
    finite: Option<f64>,
    units: Units,
) -> Result<(), String> {
    match finite {
        Some(depth) if head + TOLERANCE_M >= depth => Err(format!(
            "{subject} is {} deep, not less than the hole's `depth` ({}), which is measured \
             from the plane and includes it; give a larger `depth` or {other}.",
            in_units(head, units),
            in_units(depth, units)
        )),
        _ => Ok(()),
    }
}

/// One call takes 1 to [`MAX_HOLES`] centres.
///
/// # Errors
///
/// A sentence that says how many were given.
pub fn check_count(centres: usize) -> Result<(), String> {
    if centres == 0 || centres > MAX_HOLES {
        return Err(format!(
            "`at` holds {centres} centres; give 1 to {MAX_HOLES} (more holes take another call)."
        ));
    }
    Ok(())
}

/// Holes to place: checked by [`HoleSpec::checked`].
#[derive(Debug, Clone, PartialEq)]
pub struct HoleSpec {
    /// The document.
    pub document: DocId,
    /// The base reference plane, 1 to 3 (`RefPlanes.Item`).
    pub plane: u8,
    /// The side of the plane the holes go into: left or right.
    pub side: Side,
    /// The centres on the plane, in metres.
    pub centres: Vec<Point>,
    /// The shape of every hole.
    pub shape: HoleShape,
    /// The unit the caller gave, for texts.
    pub units: Units,
}

impl HoleSpec {
    /// The spec, when the plane, side, centres and sizes are in order.
    ///
    /// # Errors
    ///
    /// A sentence that says what was given and what to give.
    pub fn checked(self) -> Result<Self, String> {
        if !(1..=3).contains(&self.plane) {
            return Err(format!(
                "`plane` is {}; give 1, 2 or 3 (a base reference plane).",
                self.plane
            ));
        }
        if self.side == Side::Symmetric {
            return Err(ONE_SIDE.to_owned());
        }
        check_count(self.centres.len())?;
        for (at, centre) in self.centres.iter().enumerate() {
            check_point(*centre, &format!("centre {}", at.saturating_add(1)))?;
        }
        self.shape.check(self.units)?;
        self.check_spacing()?;
        Ok(self)
    }

    /// No two centres may be closer than the largest diameter: the holes would overlap.
    fn check_spacing(&self) -> Result<(), String> {
        let widest = self.shape.widest();
        for (first, a) in self.centres.iter().enumerate() {
            for (second, b) in self.centres.iter().enumerate().skip(first.saturating_add(1)) {
                let apart = a.distance_to(*b);
                if apart + TOLERANCE_M < widest {
                    return Err(format!(
                        "Centres {} and {} are {} apart, closer than the largest diameter \
                         ({}), so the holes would overlap; give centres at least that far \
                         apart.",
                        first.saturating_add(1),
                        second.saturating_add(1),
                        in_units(apart, self.units),
                        in_units(widest, self.units)
                    ));
                }
            }
        }
        Ok(())
    }
}

/// How one coordinate of a hole's centre is held.
#[derive(Debug, Clone, PartialEq)]
pub enum Located {
    /// By a driving dimension from the base axis.
    Driven {
        /// The dimension's name in the variable table, for `se_variable_set`.
        variable: Option<String>,
        /// What it measures, in metres.
        value: Option<f64>,
    },
    /// The centre lies on the base axis, where a distance dimension of zero cannot be put:
    /// this coordinate is not driven.
    OnAxis,
    /// No driving dimension could be put, with the reason: this coordinate is not driven.
    NotDriven(String),
}

/// One hole `se_hole` added.
#[derive(Debug, Clone, PartialEq)]
pub struct HoleMade {
    /// Its centre on the plane, in metres.
    pub centre: Point,
    /// The feature's name, e.g. `Hole_3`.
    pub name: Option<String>,
    /// The feature's status; a failed hole is deleted again and never listed here.
    pub status: Option<FeatureStatus>,
    /// How the centre's x is held (its distance from the base y axis).
    pub x: Located,
    /// How the centre's y is held (its distance from the base x axis).
    pub y: Located,
    /// The depth read back from a finite hole, in metres.
    pub depth: Option<f64>,
    /// The body's volume after this hole, in cubic metres.
    pub volume_after: Option<f64>,
}

/// What `se_hole` did.
#[derive(Debug, Clone, PartialEq)]
pub struct HoleDone {
    /// The reference plane's name.
    pub plane_name: Option<String>,
    /// The body's volume before the first hole, in cubic metres.
    pub volume_before: Option<f64>,
    /// How the volumes of this call were read: approximate when any was.
    pub volume_accuracy: VolumeAccuracy,
    /// The holes added, in the order of the centres.
    pub holes: Vec<HoleMade>,
    /// The number of shells of the body after the last hole: 1 for one connected solid.
    pub shells: Option<usize>,
}

impl HoleDone {
    /// The body's volume after the last hole.
    #[must_use]
    pub fn volume(&self) -> Option<f64> {
        self.holes.last().and_then(|h| h.volume_after)
    }

    /// The volume all holes removed together, when both volumes were read.
    #[must_use]
    pub fn removed(&self) -> Option<f64> {
        Some(self.volume_before? - self.volume()?)
    }

    /// The body's volume just before hole `index` (0-based) was added: the volume after the
    /// hole before it, or before the call for the first.
    #[must_use]
    pub fn volume_ahead_of(&self, index: usize) -> Option<f64> {
        match index.checked_sub(1) {
            Some(earlier) => self.holes.get(earlier)?.volume_after,
            None => self.volume_before,
        }
    }

    /// The volume hole `index` (0-based) removed.
    #[must_use]
    pub fn removed_by(&self, index: usize) -> Option<f64> {
        Some(self.volume_ahead_of(index)? - self.holes.get(index)?.volume_after?)
    }
}

/// Whether `measured` is smaller than `calculated` by more than [`HOLE_VOLUME_TOLERANCE`] of
/// it: the hole only partly met material.
#[must_use]
pub fn falls_short(measured: f64, calculated: f64) -> bool {
    measured < calculated * (1.0 - HOLE_VOLUME_TOLERANCE)
}

#[cfg(test)]
mod tests;
