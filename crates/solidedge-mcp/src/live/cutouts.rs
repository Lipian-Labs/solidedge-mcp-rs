// SPDX-License-Identifier: MIT OR Apache-2.0
//! The cutout tools' arguments, checks and text: `se_cut_extrude` and `se_cut_revolve`
//! (offered only in `full` mode). They follow the protrusion tools of [`super::modeling`]: the
//! server calls the `prepare_*` functions first (a dry run stops after them) and renders the
//! backend's answer with [`cut_text`], which is an error when the cut removed nothing or is not
//! confirmed.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{
    CUBIC_INCHES_PER_M3, RevolveArgs, SideArg, UnitsArg, document_id, dry_run_text, feature_text,
    sketch_id,
};
use crate::backend::FeatureStatus;
use crate::backend::modeling::{
    CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec, DocId, Registered, Side, angle, length,
};

/// Refusals of `se_cut_extrude`'s extent.
const BOTH_EXTENTS: &str = "Give `distance` or `through_all: true`, not both.";
/// See [`BOTH_EXTENTS`].
const NO_EXTENT: &str = "Give the cut depth as `distance` with `units`, or `through_all: true`.";
/// See [`BOTH_EXTENTS`].
const NO_UNITS: &str = "`units` is needed with `distance`: \"in\" or \"mm\".";

/// Input of `se_cut_extrude`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CutExtrudeArgs {
    /// The document id, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The sketch id se_sketch returned, e.g. "sketch-1".
    #[schemars(length(max = 32))]
    pub sketch: String,
    /// The cut depth, above zero; give this or `through_all`.
    pub distance: Option<f64>,
    /// The unit of `distance`: "in" or "mm".
    pub units: Option<UnitsArg>,
    /// true: cut through the whole body, to the "left" or "right" side only.
    pub through_all: Option<bool>,
    /// "right" (default), "left" or, for a `distance`, "symmetric" (half to each side).
    pub side: Option<SideArg>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// Input of `se_cut_revolve`: as `se_revolve`'s.
pub type CutRevolveArgs = RevolveArgs;

/// `se_cut_extrude`'s checks: exactly one of `distance` (with `units`) and `through_all`.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_cut_extrude(
    args: &CutExtrudeArgs,
    registered: &Registered,
) -> Result<CutExtrudeSpec, String> {
    let document = document_id(&args.document, registered)?;
    let (sketch, _) = sketch_id(&args.sketch, document, registered)?;
    let extent = match (args.distance, args.through_all == Some(true)) {
        (Some(_), true) => return Err(BOTH_EXTENTS.to_owned()),
        (None, false) => return Err(NO_EXTENT.to_owned()),
        (Some(distance), false) => {
            let Some(units) = args.units else {
                return Err(NO_UNITS.to_owned());
            };
            CutExtent::Finite(length(distance, units.units(), "distance")?)
        }
        (None, true) => CutExtent::ThroughAll,
    };
    let side = args.side.map_or(Side::Right, SideArg::side);
    CutExtrudeSpec::new(document, sketch, extent, side)
}

/// `se_cut_revolve`'s checks; the sketch must have an axis.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_cut_revolve(
    args: &CutRevolveArgs,
    registered: &Registered,
) -> Result<CutRevolveSpec, String> {
    let document = document_id(&args.document, registered)?;
    let (sketch, axis) = sketch_id(&args.sketch, document, registered)?;
    if !axis {
        return Err(format!(
            "Sketch {sketch} has no axis of revolution; draw a sketch with `axis` for \
             se_cut_revolve."
        ));
    }
    let angle = angle(args.angle_deg)?;
    let side = args.side.map_or(Side::Right, SideArg::side);
    Ok(CutRevolveSpec { document, sketch, angle, side })
}

/// The text of an extruded cut's dry run.
#[must_use]
pub fn cut_extrude_dry_run(spec: &CutExtrudeSpec) -> String {
    let extent = match spec.extent {
        CutExtent::Finite(depth) => format!("{depth} m deep"),
        CutExtent::ThroughAll => "through all".to_owned(),
    };
    dry_run_text(&format!(
        "{} would cut {extent} to the {} side in {}.",
        spec.sketch,
        spec.side.label(),
        spec.document
    ))
}

/// The text of a revolved cut's dry run.
#[must_use]
pub fn cut_revolve_dry_run(spec: &CutRevolveSpec, angle_deg: f64) -> String {
    dry_run_text(&format!(
        "{} would cut a revolution of {angle_deg} degrees to the {} side in {}.",
        spec.sketch,
        spec.side.label(),
        spec.document
    ))
}

/// `se_cut_extrude` / `se_cut_revolve`'s text: the feature as the protrusions report it, the
/// volume before and the volume removed. An error when the feature is not OK or no new entry
/// appeared (as for a protrusion), or when the volume did not go down or could not be read.
///
/// # Errors
///
/// The text of an error result.
pub fn cut_text(what: &str, document: DocId, done: &CutDone) -> Result<String, String> {
    let (mut out, mut ok) = match feature_text(what, document, &done.feature) {
        Ok(text) => (text, true),
        Err(text) => (text, false),
    };
    if let Some(v) = done.volume_before {
        let _ = writeln!(
            out,
            "Body volume before the cut: {v:.6e} m^3 ({:.6} in^3).",
            v * CUBIC_INCHES_PER_M3
        );
    }
    let removed = done.removed_material();
    match (done.removed(), removed) {
        (Some(r), Some(true)) => {
            let _ =
                writeln!(out, "Volume removed: {r:.6e} m^3 ({:.6} in^3).", r * CUBIC_INCHES_PER_M3);
        }
        (_, Some(false)) => {
            ok = false;
            out.push_str("Volume removed: none; the body's volume did not go down.\n");
        }
        _ => {
            ok = false;
            out.push_str(
                "Volume removed: unknown (a volume could not be read), so the cut is not \
                 confirmed. The cutout was added; check it with se_features and se_view before \
                 cutting again.\n",
            );
        }
    }
    let status = done.feature.feature.as_ref().and_then(|f| f.status);
    if removed == Some(false) || status == Some(FeatureStatus::Failed) {
        out.push_str(
            "The cut missed the body or went the wrong way. The cutout is still in the feature \
             list (nothing was deleted); try the other `side`, or check where the sketch lies.\n",
        );
    }
    if ok { Ok(out) } else { Err(out) }
}

#[cfg(test)]
mod tests;
