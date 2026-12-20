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
    CUBIC_INCHES_PER_M3, ExtentArgs, NEEDS_MATERIAL_AHEAD, NEEDS_MATERIAL_BETWEEN, RevolveArgs,
    SideArg, UnitsArg, chosen_extent, chosen_side, document_id, dry_run_text, feature_text,
    sketch_id,
};
use super::planes::PlaneArg;
use crate::backend::FeatureStatus;
use crate::backend::modeling::plane::MadePlane;
use crate::backend::modeling::{
    CutCheck, CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec, DocId, Registered, Side, angle,
};

/// Input of `se_cut_extrude`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CutExtrudeArgs {
    /// The document id, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The sketch id se_sketch returned, e.g. "sketch-1".
    #[schemars(length(max = 32))]
    pub sketch: String,
    /// The cut depth, above zero; give this, `through_all`, `through_next` or `from_plane`
    /// with `to_plane`.
    pub distance: Option<f64>,
    /// The unit of `distance`: "in" or "mm".
    pub units: Option<UnitsArg>,
    /// true: cut through the whole body, to the "left" or "right" side only.
    pub through_all: Option<bool>,
    /// true: cut to the next face of the body ahead of the profile (the first place the cut
    /// leaves the material), to the "left" or "right" side only.
    pub through_next: Option<bool>,
    /// The plane to cut from, given with `to_plane` (both or neither): a base reference plane
    /// (1, 2 or 3) or the id of a plane se_plane made, e.g. "plane-1". The cut removes what
    /// the profile covers between the two planes; they may come in either order and need not
    /// be the sketch's plane. Takes no `side`.
    pub from_plane: Option<PlaneArg>,
    /// The plane to cut to, given with `from_plane`, named the same way; not the same plane
    /// as `from_plane`.
    pub to_plane: Option<PlaneArg>,
    /// "right" (default), "left" or, for a `distance`, "symmetric" (half to each side). Leave
    /// it out with `from_plane` and `to_plane`.
    pub side: Option<SideArg>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// Input of `se_cut_revolve`: as `se_revolve`'s.
pub type CutRevolveArgs = RevolveArgs;

/// `se_cut_extrude`'s checks when no plane `se_plane` made is known (see
/// [`prepare_cut_extrude_on`], which the server calls).
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_cut_extrude(
    args: &CutExtrudeArgs,
    registered: &Registered,
) -> Result<CutExtrudeSpec, String> {
    prepare_cut_extrude_on(args, registered, &[])
}

/// `se_cut_extrude`'s checks: exactly one of `distance` (with `units`), `through_all`,
/// `through_next` and `from_plane` with `to_plane`, planes of the document (a base plane or
/// one of `planes`, the planes `se_plane` made); through all and through next to one side
/// only, and no `side` from and to.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_cut_extrude_on(
    args: &CutExtrudeArgs,
    registered: &Registered,
    planes: &[MadePlane],
) -> Result<CutExtrudeSpec, String> {
    let document = document_id(&args.document, registered)?;
    let (sketch, _) = sketch_id(&args.sketch, document, registered)?;
    let asked = ExtentArgs {
        distance: args.distance,
        units: args.units,
        through_all: args.through_all,
        through_next: args.through_next,
        from_plane: args.from_plane.as_ref(),
        to_plane: args.to_plane.as_ref(),
    };
    let extent = chosen_extent(&asked, "cut depth", (document, planes))?;
    let side = chosen_side(extent, args.side, "cut")?;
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
    let to_side = format!(" to the {} side", spec.side.label());
    let (extent, note) = match spec.extent {
        CutExtent::Finite(depth) => (format!("{depth} m deep{to_side}"), String::new()),
        CutExtent::ThroughAll | CutExtent::ThroughNext => {
            let words = spec.extent.words().unwrap_or_default();
            (format!("{words}{to_side}"), format!(" {NEEDS_MATERIAL_AHEAD}"))
        }
        CutExtent::FromTo { from, to } => {
            (format!("from {from} to {to}"), format!(" {NEEDS_MATERIAL_BETWEEN}"))
        }
    };
    dry_run_text(&format!("{} would cut {extent} in {}.{note}", spec.sketch, spec.document))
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

/// The line of what the cut removed. Whether its removal stands (`ok`) and whether it missed
/// on volume.
fn removal_line(out: &mut String, done: &CutDone) -> (bool, bool) {
    match done.check() {
        CutCheck::Removed(r) => {
            let (inches, note) = (r * CUBIC_INCHES_PER_M3, done.accuracy().note());
            let _ = writeln!(out, "Volume removed: {r:.6e} m^3 ({inches:.6} in^3){note}.");
            (true, false)
        }
        CutCheck::TooSmallToSee => {
            out.push_str(
                "Volume removed: too small to see in the approximate volume; the feature's status \
                 is OK, so the cut is not taken as a miss. Look at it with se_view.\n",
            );
            (true, false)
        }
        CutCheck::Missed => {
            out.push_str("Volume removed: none; the body's volume did not go down.\n");
            (false, true)
        }
        CutCheck::Unknown => {
            out.push_str(
                "Volume removed: unknown (a volume could not be read), so the cut is not \
                 confirmed. The cutout was added; check it with se_features and se_view before \
                 cutting again.\n",
            );
            (false, false)
        }
    }
}

/// `se_cut_extrude` / `se_cut_revolve`'s text: the feature as the protrusions report it, the
/// volume before and the volume removed. An error when the feature is not OK or no new entry
/// appeared (as for a protrusion), or when the volume did not go down or could not be read. A
/// volume read approximately that did not go down is no error when the feature is OK.
///
/// # Errors
///
/// The text of an error result.
pub fn cut_text(what: &str, document: DocId, done: &CutDone) -> Result<String, String> {
    let (mut out, feature_ok) = match feature_text(what, document, &done.feature) {
        Ok(text) => (text, true),
        Err(text) => (text, false),
    };
    if let Some(v) = done.volume_before {
        let (inches, note) = (v * CUBIC_INCHES_PER_M3, done.before_accuracy.note());
        let _ = writeln!(out, "Body volume before the cut: {v:.6e} m^3 ({inches:.6} in^3){note}.");
    }
    let (removal_ok, missed) = removal_line(&mut out, done);
    let status = done.feature.feature.as_ref().and_then(|f| f.status);
    if missed || status == Some(FeatureStatus::Failed) {
        out.push_str(
            "The cut missed the body or went the wrong way. The cutout is still in the feature \
             list (nothing was deleted); try the other `side`, or check where the sketch lies.\n",
        );
    }
    if feature_ok && removal_ok { Ok(out) } else { Err(out) }
}

#[cfg(test)]
mod tests;
