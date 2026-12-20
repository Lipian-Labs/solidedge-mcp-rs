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
//!
//! A tapped hole is a regular hole with a thread treatment ([`thread`]): its diameter is not
//! given but comes from the thread size in the hole database, and the hole is cut at the
//! thread's minor diameter ([`HoleShape::cut_at`]). A modelled thread
//! ([`HoleShape::models_thread`]) removes more than that cylinder. A pipe thread size is in
//! [`pipe`].
//!
//! A counterdrilled hole is in [`counterdrill`] and a tapered one, a regular hole with a taper
//! treatment whose wall leans, in [`taper`]. What a hole takes beside its kind and extent
//! (chamfers, what a V-bottomed hole's depth is measured to, the diameter a tapped hole is cut
//! at, a modelled thread's clearance) is in [`options`], and the tolerances on its sizes in
//! [`tolerance`]. A hole between two reference planes is in `between`, with why one with a
//! head must start on its plane.

use std::f64::consts::PI;

use super::geometry::check_point;
use super::plane::PlaneParent;
use super::{DocId, MAX_COORDINATE_M, Point, Side, TOLERANCE_M, Units};

pub use self::counterdrill::COUNTERDRILL_ANGLE_DEFAULT_DEG;
pub use self::done::{HoleDone, HoleMade, Located, falls_short};
pub use self::options::{Chamfer, ChamferAt, CutDiameter, DepthTo, HoleOptions};
pub use self::pipe::{PipeRead, ThreadFamily};
pub use self::taper::{DiameterAt, Taper, TaperBy};
pub use self::thread::{Thread, ThreadDepth, ThreadRead};
pub use self::tolerance::{
    ClassName, Deviations, Fit, FitRead, Tolerance, ToleranceGroup, ToleranceOf, Tolerances,
};

/// The most centres one call takes.
pub const MAX_HOLES: usize = 16;
/// The hole type number `HoleDataCollection.Add` gets for a simple hole, and for a tapped or
/// tapered one (a regular hole with a thread or taper treatment).
pub const HOLE_TYPE_SIMPLE: i64 = 33;
/// The hole type number of a counterbored hole.
pub const HOLE_TYPE_COUNTERBORE: i64 = 34;
/// The hole type number of a countersunk hole.
pub const HOLE_TYPE_COUNTERSINK: i64 = 35;
/// The hole type number of a counterdrilled hole (`igCounterdrillHole`).
pub const HOLE_TYPE_COUNTERDRILL: i64 = 36;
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
#[derive(Debug, Clone, PartialEq)]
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
    /// A threaded cylinder whose sizes come from the hole database.
    Tapped(Thread),
    /// A wider flat-bottomed recess at the top that narrows to the hole through a cone.
    Counterdrill {
        /// The recess's diameter, larger than the hole's.
        diameter: f64,
        /// The recess's depth, down to where the cone starts.
        depth: f64,
        /// The cone's full angle, in degrees.
        angle_deg: f64,
    },
    /// A cone frustum: the wall leans by the taper.
    Tapered(Taper),
}

impl HoleKind {
    /// The hole type number `HoleDataCollection.Add` gets.
    #[must_use]
    pub fn type_number(&self) -> i64 {
        match self {
            Self::Simple | Self::Tapped(_) | Self::Tapered(_) => HOLE_TYPE_SIMPLE,
            Self::Counterbore { .. } => HOLE_TYPE_COUNTERBORE,
            Self::Countersink { .. } => HOLE_TYPE_COUNTERSINK,
            Self::Counterdrill { .. } => HOLE_TYPE_COUNTERDRILL,
        }
    }

    /// `simple`, `counterbore`, `countersink`, `counterdrill`, `tapped` or `tapered`.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Counterbore { .. } => "counterbore",
            Self::Countersink { .. } => "countersink",
            Self::Tapped(_) => "tapped",
            Self::Counterdrill { .. } => "counterdrill",
            Self::Tapered(_) => "tapered",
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
    /// From the plane to the next face of the body.
    ThroughNext,
    /// From one reference plane to another (see [`HoleExtent::from_to`]); the side does not
    /// apply.
    FromTo {
        /// The plane the hole starts from.
        from: PlaneParent,
        /// The plane it ends at.
        to: PlaneParent,
    },
}

/// The shape every hole of one call has, in metres and degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct HoleShape {
    /// The hole's diameter; 0 for a tapped hole, whose diameter comes from its thread (see
    /// [`HoleShape::tapped`]).
    pub diameter: f64,
    /// Its kind.
    pub kind: HoleKind,
    /// Its depth, through all, to the next face, or from one plane to another.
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
    /// A tapped hole of `thread`: no diameter is given, it comes from the thread size.
    #[must_use]
    pub fn tapped(thread: Thread, extent: HoleExtent) -> Self {
        Self { diameter: 0.0, kind: HoleKind::Tapped(thread), extent }
    }

    /// The plain cylinder a tapped hole cuts: this hole's extent at `diameter`, the thread's
    /// minor diameter.
    #[must_use]
    pub fn cut_at(&self, diameter: f64) -> Self {
        Self { diameter, kind: HoleKind::Simple, extent: self.extent }
    }

    /// Whether this is a tapped hole whose thread is to be modelled (a physical thread).
    #[must_use]
    pub fn models_thread(&self) -> bool {
        matches!(&self.kind, HoleKind::Tapped(thread) if thread.physical)
    }

    /// The largest diameter of the hole: the counterbore's, countersink's or counterdrill's,
    /// a tapered hole's wide end, or its own (0 for a tapped hole until its thread is read).
    #[must_use]
    pub fn widest(&self) -> f64 {
        match self.kind {
            HoleKind::Simple | HoleKind::Tapped(_) => self.diameter,
            HoleKind::Counterbore { diameter, .. }
            | HoleKind::Countersink { diameter, .. }
            | HoleKind::Counterdrill { diameter, .. } => diameter.max(self.diameter),
            HoleKind::Tapered(taper) => {
                self.taper_other_end(taper).map_or(self.diameter, |end| end.max(self.diameter))
            }
        }
    }

    /// The height of a cone that narrows from `diameter` to the hole's: a countersink's depth
    /// from the surface to where it meets the hole.
    fn countersink_depth(&self, diameter: f64, angle_deg: f64) -> f64 {
        (diameter - self.diameter) / 2.0 / (angle_deg.to_radians() / 2.0).tan()
    }

    /// Check the sizes against each other; `units` is only for the error text.
    ///
    /// # Errors
    ///
    /// A sentence that says what was given and what to give.
    pub fn check(&self, units: Units) -> Result<(), String> {
        if let HoleKind::Tapped(thread) = &self.kind {
            check_extent(self.extent, units)?;
            return thread.check(self.extent, units);
        }
        check_size(self.diameter, "diameter", units)?;
        let finite = check_extent(self.extent, units)?;
        match self.kind {
            HoleKind::Simple | HoleKind::Tapped(_) => Ok(()),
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
            HoleKind::Counterdrill { diameter, depth, angle_deg } => {
                self.check_counterdrill((diameter, depth, angle_deg), finite, units)
            }
            HoleKind::Tapered(taper) => self.check_taper(taper, units),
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

    /// The volume a cone that narrows from `diameter` to the hole's adds to the cylinder: a
    /// frustum from the wide radius down to the hole's, less the cylinder already counted over
    /// the same height.
    fn cone_volume(&self, diameter: f64, angle_deg: f64) -> f64 {
        let (wide, r) = (diameter / 2.0, self.diameter / 2.0);
        let height = self.countersink_depth(diameter, angle_deg);
        PI * height * (wide * wide + wide * r - 2.0 * r * r) / 3.0
    }

    /// The volume the counterbore's ring, the countersink's cone or the counterdrill's ring
    /// and cone adds to the cylinder.
    fn head_volume(&self) -> f64 {
        let r = self.diameter / 2.0;
        match self.kind {
            HoleKind::Simple | HoleKind::Tapped(_) | HoleKind::Tapered(_) => 0.0,
            HoleKind::Counterbore { diameter, depth } => {
                let wide = diameter / 2.0;
                PI * (wide * wide - r * r) * depth
            }
            HoleKind::Countersink { diameter, angle_deg } => self.cone_volume(diameter, angle_deg),
            HoleKind::Counterdrill { diameter, depth, angle_deg } => {
                self.counterdrill_volume((diameter, depth, angle_deg))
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
    /// ring, the countersink's cone frustum or the counterdrill's ring and cone, plus a V
    /// bottom's cone. A tapered hole removes its cone frustum in place of the cylinder.
    #[must_use]
    pub fn volume_over(&self, length: f64) -> f64 {
        if let HoleKind::Tapered(taper) = self.kind {
            return taper.volume(self.diameter, length) + self.bottom_volume();
        }
        let r = self.diameter / 2.0;
        PI * r * r * length + self.head_volume() + self.bottom_volume()
    }

    /// [`HoleShape::volume_over`] the hole's own depth; `None` for a through-all, through-next
    /// or from/to hole, whose length is the part's or the planes' and not known here, and for
    /// a tapped hole, whose diameter is its thread's (see [`HoleShape::cut_at`]).
    #[must_use]
    pub fn volume(&self) -> Option<f64> {
        if let HoleKind::Tapped(_) = self.kind {
            return None;
        }
        match self.extent {
            HoleExtent::Finite { depth, .. } => Some(self.volume_over(depth)),
            HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. } => None,
        }
    }
}

/// A depth and a V bottom's angle checked; the depth of a finite hole.
fn check_extent(extent: HoleExtent, units: Units) -> Result<Option<f64>, String> {
    match extent {
        HoleExtent::Finite { depth, bottom_angle_deg } => {
            check_size(depth, "depth", units)?;
            check_bottom_angle(bottom_angle_deg)?;
            Ok(Some(depth))
        }
        HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. } => Ok(None),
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
    /// What every hole takes beside its kind and extent.
    pub options: HoleOptions,
    /// The unit the caller gave, for texts.
    pub units: Units,
}

impl HoleSpec {
    /// The spec, when the plane, side, centres and sizes are in order (a hole with a head
    /// between two planes starts on the plane).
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
        self.shape.check_head_start(self.plane)?;
        self.options.check(&self.shape, self.units)?;
        self.check_spacing(self.shape.widest())?;
        Ok(self)
    }

    /// No two centres may be closer than `widest`, the largest diameter: the holes would
    /// overlap. A tapped hole's is known only once its thread is read, and checked then.
    ///
    /// # Errors
    ///
    /// A sentence that names the two centres.
    pub fn check_spacing(&self, widest: f64) -> Result<(), String> {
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

mod between;
pub mod counterdrill;
mod done;
pub mod options;
pub mod pipe;
pub mod taper;
#[cfg(test)]
mod tests;
pub mod thread;
pub mod tolerance;
