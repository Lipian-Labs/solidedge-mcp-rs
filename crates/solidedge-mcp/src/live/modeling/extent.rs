// SPDX-License-Identifier: MIT OR Apache-2.0
//! The extent of `se_extrude` and `se_cut_extrude`: the choice between `distance`,
//! `through_all`, `through_next` and `from_plane` with `to_plane`, the side that goes with it,
//! `se_extrude`'s checks, the dry-run text of an extrusion and the line that names the extent
//! read back from the made feature. `se_hole` takes its two planes and the refusal of a `side`
//! with them from here too.

use super::{ExtrudeArgs, SideArg, UnitsArg, document_id, dry_run_text, sketch_id};
use crate::backend::modeling::plane::{MadePlane, PlaneParent};
use crate::backend::modeling::{
    DocId, Extent, ExtrudeSpec, FeatureDone, Registered, Side, extent_type_words, length,
};
use crate::live::planes::{PlaneArg, plane_site};

/// The refusal of more than one extent.
const SEVERAL: &str = "Give only one of `distance`, `through_all: true`, `through_next: true` \
    and `from_plane` with `to_plane`.";
/// The refusal of one plane of a from/to extent without the other.
const BOTH_PLANES: &str = "`from_plane` and `to_plane` go together: give both, the two planes \
    the feature runs between.";
/// The refusal of a `distance` without its unit.
const NO_UNITS: &str = "`units` is needed with `distance`: \"in\" or \"mm\".";
/// What a dry run of a through-all or through-next protrusion cannot check.
const NEEDS_BODY_AHEAD: &str = "The part must already have a body, with material ahead of the \
    profile on that side; a dry run cannot check either.";
/// What a dry run of a from/to protrusion cannot check.
const NEEDS_BODY: &str = "The part must already have a body; a dry run cannot check that.";
/// What a dry run of a through-all or through-next cut cannot check.
pub(in crate::live) const NEEDS_MATERIAL_AHEAD: &str = "Material must lie ahead of the profile \
    on that side; a dry run cannot check that.";
/// What a dry run of a from/to cut cannot check.
pub(in crate::live) const NEEDS_MATERIAL_BETWEEN: &str = "Material must lie between the two \
    planes where the profile reaches; a dry run cannot check that.";

/// The extent arguments of an extrusion tool.
#[derive(Debug, Clone, Copy)]
pub(in crate::live) struct ExtentArgs<'a> {
    /// `distance`.
    pub(in crate::live) distance: Option<f64>,
    /// `units`.
    pub(in crate::live) units: Option<UnitsArg>,
    /// `through_all`.
    pub(in crate::live) through_all: Option<bool>,
    /// `through_next`.
    pub(in crate::live) through_next: Option<bool>,
    /// `from_plane`.
    pub(in crate::live) from_plane: Option<&'a PlaneArg>,
    /// `to_plane`.
    pub(in crate::live) to_plane: Option<&'a PlaneArg>,
}

/// The one extent `args` gives: a `distance` with `units`, `through_all: true`,
/// `through_next: true`, or `from_plane` with `to_plane`. `site` is the document and the
/// planes `se_plane` made: a plane is a base plane or one of those, in that document. `size`
/// names the distance in words, e.g. `cut depth`.
///
/// # Errors
///
/// The text of an error result: no extent, more than one, a distance without units or out of
/// range, one plane without the other, a plane that is not known, or the same plane twice.
pub(in crate::live) fn chosen_extent(
    args: &ExtentArgs<'_>,
    size: &str,
    site: (DocId, &[MadePlane]),
) -> Result<Extent, String> {
    let (all, next) = (args.through_all == Some(true), args.through_next == Some(true));
    let between = args.from_plane.is_some() || args.to_plane.is_some();
    match (args.distance, all, next, between) {
        (None, false, false, false) => Err(format!(
            "Give the {size} as `distance` with `units`, or `through_all: true`, or \
             `through_next: true`, or `from_plane` with `to_plane`."
        )),
        (Some(distance), false, false, false) => {
            let Some(units) = args.units else {
                return Err(NO_UNITS.to_owned());
            };
            Ok(Extent::Finite(length(distance, units.units(), "distance")?))
        }
        (None, true, false, false) => Ok(Extent::ThroughAll),
        (None, false, true, false) => Ok(Extent::ThroughNext),
        (None, false, false, true) => between_planes(args, site),
        _ => Err(SEVERAL.to_owned()),
    }
}

/// The from/to extent of `args`, which names at least one plane.
fn between_planes(args: &ExtentArgs<'_>, site: (DocId, &[MadePlane])) -> Result<Extent, String> {
    let (from, to) = plane_pair((args.from_plane, args.to_plane), site)?;
    Extent::from_to(from, to)
}

/// The planes `from_plane` and `to_plane` name, of which at least one was given: both are
/// needed, each a base plane or one of the planes `se_plane` made in the document of `site`.
/// Also the planes of a from/to hole.
///
/// # Errors
///
/// The text of an error result: one plane without the other, or a plane that is not known.
pub(in crate::live) fn plane_pair(
    (from, to): (Option<&PlaneArg>, Option<&PlaneArg>),
    site: (DocId, &[MadePlane]),
) -> Result<(PlaneParent, PlaneParent), String> {
    let (Some(from), Some(to)) = (from, to) else {
        return Err(BOTH_PLANES.to_owned());
    };
    let from = plane_site(from, "from_plane", site)?.parent;
    let to = plane_site(to, "to_plane", site)?.parent;
    Ok((from, to))
}

/// The refusal of a `side` given with `from_plane` and `to_plane`; `what` is the feature in
/// words, `cut`, `extrusion` or `hole`.
pub(in crate::live) fn side_between(what: &str) -> String {
    format!(
        "`side` does not apply between `from_plane` and `to_plane`: the {what} runs from one \
         plane to the other. Leave `side` out."
    )
}

/// The side for `extent`: `side`, or "right" when it is left out. `what` is the feature in
/// words, `cut` or `extrusion`.
///
/// # Errors
///
/// The text of an error result: a `side` given from and to, which has no side, or a symmetric
/// through-all or through-next feature.
pub(in crate::live) fn chosen_side(
    extent: Extent,
    side: Option<SideArg>,
    what: &str,
) -> Result<Side, String> {
    if let (Extent::FromTo { .. }, Some(_)) = (extent, side) {
        return Err(side_between(what));
    }
    let side = side.map_or(Side::Right, SideArg::side);
    extent.check_side(side, what)?;
    Ok(side)
}

/// `se_extrude`'s checks: exactly one of `distance` (with `units`), `through_all`,
/// `through_next` and `from_plane` with `to_plane`, planes of the document (a base plane or
/// one of `planes`, the planes `se_plane` made); through all and through next to one side
/// only, and no `side` from and to.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_extrude_on(
    args: &ExtrudeArgs,
    registered: &Registered,
    planes: &[MadePlane],
) -> Result<ExtrudeSpec, String> {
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
    let extent = chosen_extent(&asked, "extrusion distance", (document, planes))?;
    let side = chosen_side(extent, args.side, "extrusion")?;
    Ok(ExtrudeSpec { document, sketch, extent, side })
}

/// ` to the right side`: where a feature with a side goes.
fn to_side(side: Side) -> String {
    format!(" to the {} side", side.label())
}

/// The text of an extruded protrusion's dry run.
#[must_use]
pub fn extrude_dry_run(spec: &ExtrudeSpec) -> String {
    let (extent, note) = match spec.extent {
        Extent::Finite(metres) => (format!("{metres} m{}", to_side(spec.side)), String::new()),
        Extent::ThroughAll | Extent::ThroughNext => {
            let words = spec.extent.words().unwrap_or_default();
            (format!("{words}{}", to_side(spec.side)), format!(" {NEEDS_BODY_AHEAD}"))
        }
        Extent::FromTo { from, to } => (format!("from {from} to {to}"), format!(" {NEEDS_BODY}")),
    };
    dry_run_text(&format!("{} would be extruded {extent} in {}.{note}", spec.sketch, spec.document))
}

/// The line that names the extent read back from a through-all, through-next or from/to
/// feature; nothing for a feature whose `ExtentType` was not read.
pub(super) fn extent_line(done: &FeatureDone) -> String {
    done.extent_type
        .map(|raw| format!("Extent: {} (ExtentType {raw} read back).\n", extent_type_words(raw)))
        .unwrap_or_default()
}
