// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a hole takes beside its kind and extent: chamfers at its start, end and neck, what
//! the depth of a V-bottomed hole is measured to, the diameter a tapped hole is cut at, and
//! the clearance of a modelled thread; with the checks that need no Solid Edge. The tolerances
//! on its sizes are in [`super::tolerance`].
//!
//! Measured on Solid Edge 2026, on a 6 mm hole through 20 mm (565.487 mm^3 plain) unless said:
//!
//! - A chamfer of 1 mm at 45 degrees at the start removes 575.959 mm^3, at 30 degrees 583.625
//!   and at 60 degrees 571.533; at the end alone 575.959, at both 586.431. The end chamfer is
//!   ignored on a hole with a depth. On a counterbore (6 mm, 11 mm wide and 5 mm deep, 15 mm
//!   deep, 757.909 mm^3) a neck chamfer gives 768.381 and a start chamfer 776.235. So a
//!   chamfered hole removes more than the calculated plain hole.
//! - A 6 mm hole 10 mm deep with a V bottom of 118 degrees removes 299.732 mm^3 with the depth
//!   measured to the flat (where the cone starts) and 248.765 measured to the cone's tip.
//! - An M6 hole is cut at the thread's minor diameter (4.917 mm, 379.770 mm^3) unless asked
//!   for the tap drill diameter (5.00001 mm, 392.701) or the nominal one (6 mm, 565.487).
//! - A modelled M6 thread removes 459.06 mm^3, and 474.712 with a clearance of 0.1 mm.

use super::tolerance::Tolerances;
use super::{HoleExtent, HoleKind, HoleShape, ThreadRead, check_size, in_units};
use crate::backend::modeling::{TOLERANCE_M, Units};

/// A chamfer's angle used when none is given, in degrees.
pub const CHAMFER_ANGLE_DEFAULT_DEG: f64 = 45.0;
/// A chamfer's angle must be below this, in degrees.
pub const CHAMFER_ANGLE_LIMIT_DEG: f64 = 90.0;
/// The first argument of the hole data's chamfer calls: the chamfer is on.
pub const CHAMFER_ON: i64 = 1;
/// `HoleData.VBottomDimType`: the depth is measured to where the cone starts
/// (`igVBottomDimToFlat`).
pub const DEPTH_TO_FLAT: i64 = 145;
/// `HoleData.VBottomDimType`: the depth is measured to the cone's tip (`igVBottomDimToV`).
pub const DEPTH_TO_TIP: i64 = 146;
/// `HoleData.ThreadDiameterOption`: the hole is cut at the tap drill diameter.
pub const CUT_AT_TAP_DRILL: i64 = 0;
/// `HoleData.ThreadDiameterOption`: the hole is cut at the thread's minor diameter.
pub const CUT_AT_MINOR: i64 = 1;
/// `HoleData.ThreadDiameterOption`: the hole is cut at the thread's nominal diameter.
pub const CUT_AT_NOMINAL: i64 = 2;
/// The first argument of `HoleData.SetPhysicalThreadClearance`: the clearance is a length
/// (`sePhysicalThreadClearanceTypeAbsolute`).
pub const THREAD_CLEARANCE_ABSOLUTE: i64 = 1;

/// Why an end chamfer is refused.
const END_NEEDS_THROUGH: &str = "`end_chamfer` is for a hole that goes through the part: Solid \
    Edge ignores it on a hole with a `depth`. Leave it out, or give `through_all: true`.";
/// Why a neck chamfer is refused.
const NECK_NEEDS_COUNTERBORE: &str = "`neck_chamfer` is for a counterbore hole (the edge where \
    its recess meets the hole); leave it out, or give `kind` \"counterbore\".";
/// Why `depth_to` is refused.
const DEPTH_TO_NEEDS_V: &str = "`depth_to` is for a hole with a `depth` and a `bottom_angle` (a \
    V bottom); leave it out, or give both.";
/// Why `depth_to` is refused on a tapered hole.
const DEPTH_TO_NOT_TAPERED: &str = "`depth_to` given for a tapered hole, where it was not \
    measured; leave it out (the depth is measured to where the V bottom starts).";
/// Why `cut_diameter` is refused on a hole without a thread.
const CUT_NEEDS_TAPPED: &str = "`cut_diameter` is for a tapped hole; leave it out, or give \
    `kind` \"tapped\".";
/// Why `cut_diameter` is refused with a modelled thread.
const CUT_NOT_MODELLED: &str = "`cut_diameter` cannot be given with `physical_thread: true` (a \
    modelled thread was not measured with it); leave one of them out.";
/// Why `thread_clearance` is refused.
const CLEARANCE_NEEDS_MODELLED: &str = "`thread_clearance` is for a modelled thread: give it \
    with `kind` \"tapped\" and `physical_thread: true`, or leave it out.";

/// Which edge of a hole a chamfer breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChamferAt {
    /// Where the hole starts, on the plane.
    Start,
    /// Where a hole that goes through leaves the part.
    End,
    /// Where a counterbore's recess meets the hole.
    Neck,
}

impl ChamferAt {
    /// The tool argument that asks for this chamfer.
    #[must_use]
    pub fn argument(self) -> &'static str {
        match self {
            Self::Start => "start_chamfer",
            Self::End => "end_chamfer",
            Self::Neck => "neck_chamfer",
        }
    }

    /// `start`, `end` or `neck`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Neck => "neck",
        }
    }

    /// A hole of `shape` must have this edge, as far as it was measured: a start chamfer on a
    /// simple, tapped or counterbore hole, an end chamfer on a hole that goes through, a neck
    /// chamfer on a counterbore. A tapered hole takes none.
    fn check_fits(self, shape: &HoleShape) -> Result<(), String> {
        let kind = &shape.kind;
        if matches!(kind, HoleKind::Tapered(_)) {
            return Err(format!(
                "`{}` given for a tapered hole, where it was not measured; leave it out.",
                self.argument()
            ));
        }
        let fits = match self {
            Self::Start => matches!(
                kind,
                HoleKind::Simple | HoleKind::Tapped(_) | HoleKind::Counterbore { .. }
            ),
            Self::End => goes_through(shape.extent),
            Self::Neck => matches!(kind, HoleKind::Counterbore { .. }),
        };
        if fits {
            return Ok(());
        }
        Err(match self {
            Self::Start => format!(
                "`start_chamfer` given for a {} hole, where it was not measured; only a simple, \
                 tapped or counterbore hole takes it. Leave it out.",
                kind.label()
            ),
            Self::End => END_NEEDS_THROUGH.to_owned(),
            Self::Neck => NECK_NEEDS_COUNTERBORE.to_owned(),
        })
    }
}

/// Whether a hole of `extent` goes through the part, so that it has an end to chamfer.
fn goes_through(extent: HoleExtent) -> bool {
    matches!(extent, HoleExtent::ThroughAll)
}

/// A chamfer on one edge of a hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chamfer {
    /// How far the chamfer reaches from the edge, across the hole's axis, in metres.
    pub setback: f64,
    /// The chamfer's angle from the hole's axis, in degrees.
    pub angle_deg: f64,
}

impl Chamfer {
    /// The setback must be a length above zero and the angle above 0 and below
    /// [`CHAMFER_ANGLE_LIMIT_DEG`]; `at` and `units` are for the error text.
    fn check(self, at: ChamferAt, units: Units) -> Result<(), String> {
        let argument = at.argument();
        check_size(self.setback, &format!("{argument}.setback"), units)?;
        let angle = self.angle_deg;
        if !angle.is_finite() || angle <= 0.0 || angle >= CHAMFER_ANGLE_LIMIT_DEG {
            return Err(format!(
                "`{argument}.angle` is {angle} degrees; give an angle above 0 and below \
                 {CHAMFER_ANGLE_LIMIT_DEG} (left out, it is {CHAMFER_ANGLE_DEFAULT_DEG})."
            ));
        }
        Ok(())
    }
}

/// What the depth of a hole with a V bottom is measured to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepthTo {
    /// Where the cone starts; the cone lies below the depth.
    Flat,
    /// The cone's tip; the cone lies inside the depth.
    Tip,
}

impl DepthTo {
    /// The number `HoleData.VBottomDimType` gets.
    #[must_use]
    pub fn constant(self) -> i64 {
        match self {
            Self::Flat => DEPTH_TO_FLAT,
            Self::Tip => DEPTH_TO_TIP,
        }
    }
}

/// The diameter of its thread a tapped hole is cut at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CutDiameter {
    /// The thread's minor diameter, as Solid Edge does when nothing is asked.
    #[default]
    Minor,
    /// The tap drill diameter.
    TapDrill,
    /// The thread's nominal diameter.
    Nominal,
}

impl CutDiameter {
    /// The number `HoleData.ThreadDiameterOption` gets.
    #[must_use]
    pub fn constant(self) -> i64 {
        match self {
            Self::Minor => CUT_AT_MINOR,
            Self::TapDrill => CUT_AT_TAP_DRILL,
            Self::Nominal => CUT_AT_NOMINAL,
        }
    }

    /// `minor`, `tap drill` or `nominal`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Minor => "minor",
            Self::TapDrill => "tap drill",
            Self::Nominal => "nominal",
        }
    }

    /// This diameter of the thread `read` back, in metres.
    #[must_use]
    pub fn of(self, read: &ThreadRead) -> Option<f64> {
        match self {
            Self::Minor => read.minor,
            Self::TapDrill => read.tap_drill,
            Self::Nominal => read.nominal,
        }
    }
}

/// What every hole of one call takes beside its kind and extent; nothing by default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HoleOptions {
    /// A chamfer where the hole starts.
    pub start_chamfer: Option<Chamfer>,
    /// A chamfer where a hole that goes through leaves the part.
    pub end_chamfer: Option<Chamfer>,
    /// A chamfer where a counterbore's recess meets the hole.
    pub neck_chamfer: Option<Chamfer>,
    /// What the depth of a hole with a V bottom is measured to; `None` leaves Solid Edge's
    /// own choice, the flat.
    pub depth_to: Option<DepthTo>,
    /// The diameter a tapped hole is cut at; `None` leaves Solid Edge's own choice, the minor
    /// diameter.
    pub cut_diameter: Option<CutDiameter>,
    /// The clearance of a modelled thread, in metres.
    pub thread_clearance: Option<f64>,
    /// The tolerances on the hole's sizes: stored on the hole, they change nothing in the solid.
    pub tolerances: Tolerances,
}

/// The height of a V bottom's cone of `angle_deg` on a hole of `diameter`.
fn tip_height(diameter: f64, angle_deg: f64) -> f64 {
    diameter / 2.0 / (angle_deg.to_radians() / 2.0).tan()
}

impl HoleOptions {
    /// The chamfers asked for, in the order start, end, neck.
    pub fn chamfers(&self) -> impl Iterator<Item = (ChamferAt, Chamfer)> {
        [
            (ChamferAt::Start, self.start_chamfer),
            (ChamferAt::End, self.end_chamfer),
            (ChamferAt::Neck, self.neck_chamfer),
        ]
        .into_iter()
        .filter_map(|(at, chamfer)| chamfer.map(|chamfer| (at, chamfer)))
    }

    /// Whether any chamfer is asked for.
    #[must_use]
    pub fn has_chamfer(&self) -> bool {
        self.chamfers().next().is_some()
    }

    /// The diameter a tapped hole is cut at.
    #[must_use]
    pub fn cut(&self) -> CutDiameter {
        self.cut_diameter.unwrap_or_default()
    }

    /// The diameter a tapped hole whose thread `read` back is cut at, in metres.
    #[must_use]
    pub fn cut_at(&self, read: &ThreadRead) -> Option<f64> {
        self.cut().of(read)
    }

    /// The volume a hole of `shape` with a depth removes from solid material, in cubic metres,
    /// without its chamfers: [`HoleShape::volume_over`] the depth, or over the depth less the
    /// cone's height when the depth is measured to the tip of a V bottom. `None` for a hole
    /// without a depth and for a tapped hole (see [`HoleShape::cut_at`]).
    #[must_use]
    pub fn volume(&self, shape: &HoleShape) -> Option<f64> {
        if matches!(shape.kind, HoleKind::Tapped(_)) {
            return None;
        }
        let HoleExtent::Finite { depth, bottom_angle_deg } = shape.extent else {
            return None;
        };
        let cylinder = match (self.depth_to, bottom_angle_deg) {
            (Some(DepthTo::Tip), Some(angle)) => depth - tip_height(shape.diameter, angle),
            _ => depth,
        };
        Some(shape.volume_over(cylinder))
    }

    /// Check the options against a hole of `shape`; `units` is only for the error text.
    ///
    /// # Errors
    ///
    /// A sentence that says what was given and what to give.
    pub fn check(&self, shape: &HoleShape, units: Units) -> Result<(), String> {
        for (at, chamfer) in self.chamfers() {
            at.check_fits(shape)?;
            chamfer.check(at, units)?;
        }
        self.check_depth_to(shape, units)?;
        self.check_thread(shape, units)?;
        self.tolerances.check(shape, units)
    }

    /// `depth_to` needs a depth and a V bottom, and a depth measured to the tip must be more
    /// than the cone's height (not known for a tapped hole until its thread is read). A
    /// tapered hole does not take it.
    fn check_depth_to(&self, shape: &HoleShape, units: Units) -> Result<(), String> {
        let Some(depth_to) = self.depth_to else {
            return Ok(());
        };
        if matches!(shape.kind, HoleKind::Tapered(_)) {
            return Err(DEPTH_TO_NOT_TAPERED.to_owned());
        }
        let HoleExtent::Finite { depth, bottom_angle_deg: Some(angle) } = shape.extent else {
            return Err(DEPTH_TO_NEEDS_V.to_owned());
        };
        let cone = tip_height(shape.diameter, angle);
        if depth_to == DepthTo::Tip && cone + TOLERANCE_M >= depth {
            return Err(format!(
                "`depth_to` is \"tip\", and the V bottom's cone is {} high, not less than the \
                 hole's `depth` ({}), which then includes it; give a larger `depth`, or \
                 `depth_to` \"flat\".",
                in_units(cone, units),
                in_units(depth, units)
            ));
        }
        Ok(())
    }

    /// `cut_diameter` needs a tapped hole whose thread is not modelled, and
    /// `thread_clearance` one whose thread is.
    fn check_thread(&self, shape: &HoleShape, units: Units) -> Result<(), String> {
        let tapped = matches!(shape.kind, HoleKind::Tapped(_));
        let modelled = shape.models_thread();
        if self.cut_diameter.is_some() && !tapped {
            return Err(CUT_NEEDS_TAPPED.to_owned());
        }
        if self.cut_diameter.is_some() && modelled {
            return Err(CUT_NOT_MODELLED.to_owned());
        }
        let Some(clearance) = self.thread_clearance else {
            return Ok(());
        };
        if !modelled {
            return Err(CLEARANCE_NEEDS_MODELLED.to_owned());
        }
        check_size(clearance, "thread_clearance", units)
    }
}
