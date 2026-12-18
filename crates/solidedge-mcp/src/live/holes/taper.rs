// SPDX-License-Identifier: MIT OR Apache-2.0
//! The arguments of `se_hole` for a tapered hole (`taper` and `diameter_at`), and their
//! conversion to the backend's kind. `taper` is read into a plain struct of optional fields,
//! so that giving both an angle and a ratio, or neither, is refused here in the tool's own
//! words. The taper's range, the depth a tapered hole needs and what else it takes are checked
//! with the hole's other sizes, by the backend's plain data.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{
    HeadSize, HoleArgs, counterbore_sizes, countersink_sizes, refuse_foreign, thread_sizes,
};
use crate::backend::modeling::hole::{DiameterAt, HoleKind, Taper, TaperBy};

/// What a tapered hole lacks.
const NO_TAPER: &str = "A tapered hole needs `taper`: {\"angle\": degrees} (between the hole's \
    wall and its axis) or {\"ratio\": number} (the change of the radius per unit of depth).";
/// Why a taper with an angle and a ratio is refused.
const BOTH: &str = "`taper` has both `angle` and `ratio`; give only one of them.";
/// Why a taper without an angle or a ratio is refused.
const NEITHER: &str = "`taper` is empty; give `angle` (degrees between the hole's wall and its \
    axis) or `ratio` (the change of the radius per unit of depth).";

/// How much the wall of a tapered hole leans: exactly one of `angle` and `ratio`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize, JsonSchema)]
pub struct TaperArg {
    /// The angle between the hole's wall and its axis (per side) in degrees, above 0 and
    /// below 90, e.g. 5.
    pub angle: Option<f64>,
    /// In place of `angle`: the change of the radius per unit of depth, above zero, e.g. 0.1
    /// (1 mm of radius per 10 mm of depth).
    pub ratio: Option<f64>,
}

/// The end of a tapered hole its `diameter` is given at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DiameterAtArg {
    /// The bottom (the default, as in Solid Edge): the hole widens upwards.
    Bottom,
    /// The top, on the plane: the hole narrows downwards.
    Top,
}

impl DiameterAtArg {
    /// The backend's value.
    fn diameter_at(self) -> DiameterAt {
        match self {
            Self::Bottom => DiameterAt::Bottom,
            Self::Top => DiameterAt::Top,
        }
    }
}

/// The arguments only a tapered hole takes.
pub(super) fn taper_sizes(args: &HoleArgs) -> [HeadSize; 2] {
    [("taper", args.taper.is_some()), ("diameter_at", args.diameter_at.is_some())]
}

/// How much the wall leans, as `arg` asks: an angle or a ratio, never both and never neither.
fn taper_by(arg: TaperArg) -> Result<TaperBy, String> {
    match (arg.angle, arg.ratio) {
        (Some(_), Some(_)) => Err(BOTH.to_owned()),
        (None, None) => Err(NEITHER.to_owned()),
        (Some(angle), None) => Ok(TaperBy::Angle(angle)),
        (None, Some(ratio)) => Ok(TaperBy::Ratio(ratio)),
    }
}

/// A tapered hole's taper: no counterbore, countersink or thread, a `taper`, and the end its
/// diameter is at, the bottom when not given.
pub(super) fn tapered_kind(args: &HoleArgs) -> Result<HoleKind, String> {
    let heads = [counterbore_sizes(args), countersink_sizes(args)].concat();
    refuse_foreign("tapered", &[heads.as_slice(), thread_sizes(args).as_slice()].concat())?;
    let by = taper_by(args.taper.ok_or_else(|| NO_TAPER.to_owned())?)?;
    let diameter_at = args.diameter_at.map(DiameterAtArg::diameter_at).unwrap_or_default();
    Ok(HoleKind::Tapered(Taper { by, diameter_at }))
}
