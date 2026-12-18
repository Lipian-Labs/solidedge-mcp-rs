// SPDX-License-Identifier: MIT OR Apache-2.0
//! The arguments of `se_hole` for what a hole takes beside its kind and extent (chamfers, what
//! a V-bottomed hole's depth is measured to, the diameter a tapped hole is cut at, a modelled
//! thread's clearance), and their conversion to the backend's options in metres and degrees.
//! The tolerances are read in `tolerances` and carried with the options.
//! Which hole takes which option is checked with the hole's other sizes, by the backend's
//! plain data.

use schemars::JsonSchema;
use serde::Deserialize;

use super::HoleArgs;
use super::tolerances::hole_tolerances;
use crate::backend::modeling::hole::options::CHAMFER_ANGLE_DEFAULT_DEG;
use crate::backend::modeling::hole::{Chamfer, ChamferAt, CutDiameter, DepthTo, HoleOptions};
use crate::backend::modeling::{Units, length};

/// A chamfer on one edge of a hole.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
pub struct ChamferArg {
    /// How far the chamfer reaches from the edge, across the hole's axis, in the call's
    /// `units`; above zero.
    pub setback: f64,
    /// The chamfer's angle from the hole's axis in degrees, above 0 and below 90 (default 45).
    pub angle: Option<f64>,
}

/// What the depth of a hole with a V bottom is measured to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DepthToArg {
    /// Where the cone starts (the default).
    Flat,
    /// The cone's tip.
    Tip,
}

impl DepthToArg {
    /// The backend's value.
    fn depth_to(self) -> DepthTo {
        match self {
            Self::Flat => DepthTo::Flat,
            Self::Tip => DepthTo::Tip,
        }
    }
}

/// The diameter of its thread a tapped hole is cut at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CutDiameterArg {
    /// The thread's minor diameter (the default).
    Minor,
    /// The tap drill diameter.
    TapDrill,
    /// The thread's nominal diameter.
    Nominal,
}

impl CutDiameterArg {
    /// The backend's value.
    fn cut(self) -> CutDiameter {
        match self {
            Self::Minor => CutDiameter::Minor,
            Self::TapDrill => CutDiameter::TapDrill,
            Self::Nominal => CutDiameter::Nominal,
        }
    }
}

/// The chamfer `at` as asked, its setback in metres and its angle 45 degrees when not given.
fn chamfer(
    arg: Option<ChamferArg>,
    at: ChamferAt,
    units: Units,
) -> Result<Option<Chamfer>, String> {
    let Some(arg) = arg else {
        return Ok(None);
    };
    let setback = length(arg.setback, units, &format!("{}.setback", at.argument()))?;
    let angle_deg = arg.angle.unwrap_or(CHAMFER_ANGLE_DEFAULT_DEG);
    Ok(Some(Chamfer { setback, angle_deg }))
}

/// The options `args` ask for, with lengths in metres.
pub(super) fn hole_options(args: &HoleArgs, units: Units) -> Result<HoleOptions, String> {
    let clearance = args.thread_clearance.map(|c| length(c, units, "thread_clearance"));
    Ok(HoleOptions {
        start_chamfer: chamfer(args.start_chamfer, ChamferAt::Start, units)?,
        end_chamfer: chamfer(args.end_chamfer, ChamferAt::End, units)?,
        neck_chamfer: chamfer(args.neck_chamfer, ChamferAt::Neck, units)?,
        depth_to: args.depth_to.map(DepthToArg::depth_to),
        cut_diameter: args.cut_diameter.map(CutDiameterArg::cut),
        thread_clearance: clearance.transpose()?,
        tolerances: hole_tolerances(args.tolerances.as_ref(), units)?,
    })
}
