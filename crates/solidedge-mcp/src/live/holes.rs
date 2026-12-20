// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hole tool's arguments, checks and text: `se_hole` (offered only in `full` mode). It
//! follows the cutout tools of [`super::cutouts`]: the server calls [`prepare_hole_on`] first
//! (a dry run stops after it) and renders the backend's answer with [`hole_text`], which is an
//! error when a hole is not confirmed. The texts are in `text`, and the choice of the extent
//! (a depth, through all, through next, or between two planes) in `extent`.
//!
//! A tapped hole takes no `diameter`: it comes from the thread `size` in the hole database the
//! `standard` names, and only the real call can check that size (Solid Edge has no call that
//! lists the sizes), so a dry run says it is checked when the hole is made. Its thread is
//! cosmetic unless `physical_thread` asks for it to be modelled, which only the real call can
//! confirm too. Whether the size is a pipe thread is known only then as well: the answer names
//! the family, and a modelled thread on a tapered pipe size is refused by the backend.
//!
//! A counterdrill takes the two sizes of a counterbore and the angle of a countersink. A
//! tapered hole's arguments are in `taper`. The arguments for chamfers and the other options
//! of a hole are in `options`, and the one for the tolerances on its sizes in `tolerances`.

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{SideArg, UnitsArg, document_id, side_between};
use super::planes::PlaneArg;
use super::safe_text;
use crate::backend::modeling::hole::{
    COUNTERDRILL_ANGLE_DEFAULT_DEG, COUNTERSINK_ANGLE_DEFAULT_DEG, HoleExtent, HoleKind, HoleShape,
    HoleSpec, Thread, ThreadDepth, check_count,
};
use crate::backend::modeling::plane::MadePlane;
use crate::backend::modeling::{DocId, Point, Registered, Side, Units, length};

use self::extent::hole_extent;
use self::options::hole_options;
pub use self::options::{ChamferArg, CutDiameterArg, DepthToArg};
pub use self::taper::{DiameterAtArg, TaperArg};
use self::taper::{taper_sizes, tapered_kind};
pub(super) use self::text::volume_words;
pub use self::text::{hole_dry_run, hole_text};
pub use self::tolerances::{ToleranceArg, TolerancesArg};

/// The words that ask for a tapped hole.
const TAPPED_WORDS: [&str; 4] = ["tapped", "threaded", "thread", "tap"];
/// What a counterbore lacks.
const NO_COUNTERBORE: &str = "A counterbore needs `counterbore_diameter` and `counterbore_depth`.";
/// What a counterdrill lacks.
const NO_COUNTERDRILL: &str = "A counterdrill needs `counterbore_diameter` and \
    `counterbore_depth` (the diameter and the depth of its wide part).";
/// What a countersink lacks.
const NO_COUNTERSINK: &str = "A countersink needs `countersink_diameter`.";
/// What a simple, counterbored or countersunk hole lacks.
const NO_DIAMETER: &str = "Give the hole's `diameter` (only a tapped hole takes none).";
/// Why a tapped hole takes no diameter.
const TAPPED_DIAMETER: &str = "`diameter` given for a tapped hole, whose diameter comes from \
    its thread `size` in the hole database; leave it out.";
/// What a tapped hole lacks.
const NO_STANDARD: &str = "A tapped hole needs `standard`: the name of the hole database to take \
    the thread from, as Solid Edge's hole dialog lists it.";
/// See [`NO_STANDARD`].
const NO_SIZE: &str = "A tapped hole needs `size`: the thread size exactly as the hole database \
    names it, e.g. \"M6\" or \"1/4-20 UNC\".";

/// A hole's centre on the plane, in the call's `units`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
pub struct CentreArg {
    /// Along the plane's x axis.
    pub x: f64,
    /// Along the plane's y axis.
    pub y: f64,
}

/// Input of `se_hole`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HoleArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The base reference plane the centres lie on, 1, 2 or 3, as for se_sketch.
    #[schemars(range(min = 1, max = 3))]
    pub plane: u8,
    /// The unit of every length and coordinate: "in" or "mm".
    pub units: UnitsArg,
    /// 1 to 16 hole centres on the plane, e.g. [{"x": 10, "y": 5}]. No two may be closer than
    /// the largest diameter.
    #[schemars(length(min = 1, max = 16))]
    pub at: Vec<CentreArg>,
    /// "simple" (default), "counterbore", "countersink", "counterdrill", "tapped" or "tapered".
    #[schemars(length(max = 32))]
    pub kind: Option<String>,
    /// The hole's diameter, above zero. Required, except for a tapped hole, which takes none:
    /// its diameter comes from the thread `size`. For a tapered hole it is the diameter at the
    /// end `diameter_at` names.
    pub diameter: Option<f64>,
    /// For a tapered hole (required): how much its wall leans, {"angle": degrees} (between the
    /// wall and the hole's axis, per side, above 0 and below 90) or {"ratio": number} (the
    /// change of the radius per unit of depth, above zero). A tapered hole needs a `depth`.
    pub taper: Option<TaperArg>,
    /// For a tapered hole: the end `diameter` is at, "bottom" (default: the hole widens
    /// upwards) or "top" (it narrows downwards and must not close before the `depth`).
    pub diameter_at: Option<DiameterAtArg>,
    /// For a counterbore or a counterdrill: the diameter of its wide part, larger than
    /// `diameter`.
    pub counterbore_diameter: Option<f64>,
    /// For a counterbore or a counterdrill: the depth of its wide part; a finite hole's `depth`
    /// includes it.
    pub counterbore_depth: Option<f64>,
    /// For a countersink: its diameter at the surface, larger than `diameter`.
    pub countersink_diameter: Option<f64>,
    /// For a countersink: its full angle in degrees, 60 to 120 (default 82). For a
    /// counterdrill: the full angle of the cone between its two diameters, above 0 and below
    /// 180 (default 118).
    pub countersink_angle: Option<f64>,
    /// For a tapped hole (required): the hole database to take the thread from, by the name
    /// Solid Edge's hole dialog lists; the sizes come from the hole database Solid Edge is set
    /// to use.
    #[schemars(length(min = 1, max = 64))]
    pub standard: Option<String>,
    /// For a tapped hole (required): the thread size exactly as that hole database names it,
    /// e.g. "M6" or "1/4-20 UNC". A size the database does not have is refused. A pipe size,
    /// e.g. "1/8-27 NPSM" (straight) or "1/8-27 NPT" (tapered), is taken too: the hole is
    /// cut as a cylinder, and the answer names the family and the size's pipe data.
    #[schemars(length(min = 1, max = 64))]
    pub size: Option<String>,
    /// For a tapped hole: how deep the thread goes, above zero and not deeper than the hole's
    /// `depth`. Left out, the thread runs the full depth of the hole.
    pub thread_depth: Option<f64>,
    /// For a tapped hole: true for a left-hand thread (default false).
    pub left_handed: Option<bool>,
    /// For a tapped hole: true to model the thread in the solid (a physical thread) instead of
    /// a cosmetic one (default false), also between two planes. The size needs a pitch in the
    /// hole database; a thread Solid Edge cannot model is refused and its hole deleted again.
    /// Refused for a tapered pipe size (e.g. "1/8-27 NPT"): Solid Edge does not model a tapered pipe thread.
    pub physical_thread: Option<bool>,
    /// For a tapped hole whose thread is not modelled: the diameter of the thread the hole is
    /// cut at, "minor" (default), "tap_drill" or "nominal".
    pub cut_diameter: Option<CutDiameterArg>,
    /// With `physical_thread: true`: the clearance of the modelled thread, a length above zero.
    pub thread_clearance: Option<f64>,
    /// The hole's depth from the plane, above zero; give exactly one of this, `through_all`,
    /// `through_next` and `from_plane` with `to_plane` (a tapered hole takes only `depth`).
    pub depth: Option<f64>,
    /// true: through the whole body.
    pub through_all: Option<bool>,
    /// true: from the plane to the next face of the body.
    pub through_next: Option<bool>,
    /// The plane the hole runs from, given with `to_plane` (both or neither): a base reference
    /// plane (1, 2 or 3) or the id of a plane se_plane made, e.g. "plane-1". The hole runs
    /// from one plane to the other, its centres still on `plane`; a simple or tapped hole in
    /// either order. Takes no `side` and no `bottom_angle`. A counterbore, countersink or
    /// counterdrill hole starts on `plane`, where its head sits, so for it `from_plane` must be
    /// the same plane as `plane`.
    pub from_plane: Option<PlaneArg>,
    /// The plane the hole runs to, given with `from_plane`, named the same way; not the same
    /// plane as `from_plane`. A hole with a head ends on it.
    pub to_plane: Option<PlaneArg>,
    /// For a hole with a `depth`: the full angle of a V bottom in degrees, above 0 and below
    /// 180 (118 is a common drill point); the depth is then measured to where the cone
    /// starts (see `depth_to`). 0 or left out: a flat bottom. A tapered hole takes it only
    /// with `diameter_at` "bottom".
    pub bottom_angle: Option<f64>,
    /// With `depth` and `bottom_angle`: what the depth is measured to, "flat" (default: where
    /// the cone starts) or "tip" (the cone's tip).
    pub depth_to: Option<DepthToArg>,
    /// A chamfer where the hole starts, e.g. {"setback": 1, "angle": 45} (the angle is from
    /// the hole's axis, 45 degrees by default): for a simple, tapped or counterbore hole.
    pub start_chamfer: Option<ChamferArg>,
    /// A chamfer where the hole leaves the part: only with `through_all`.
    pub end_chamfer: Option<ChamferArg>,
    /// For a counterbore: a chamfer where its wide part meets the hole.
    pub neck_chamfer: Option<ChamferArg>,
    /// Tolerances on the hole's sizes, one key per size: `diameter` (not for a tapped or a
    /// tapered hole), `depth` (with a `depth` only), `counterbore_diameter` and
    /// `counterbore_depth` (for a counterbore or a counterdrill) and `countersink_diameter`
    /// (for a countersink). Each is {"upper": length, "lower": length}, signed deviations in
    /// `units`; `diameter` takes {"fit": "H7"} instead, with an optional "shaft": "g6". A
    /// tolerance is stored on the hole and does not change the solid.
    pub tolerances: Option<TolerancesArg>,
    /// "right" (default) or "left": the side of the plane the holes go into, named as for
    /// se_extrude. A side that points away from the material removes nothing. Leave it out
    /// with `from_plane` and `to_plane`.
    pub side: Option<SideArg>,
    /// Check only; send nothing. A tapped hole's size, and whether its thread can be modelled,
    /// are checked when the hole is made.
    pub dry_run: Option<bool>,
}

/// A size that belongs to one kind only, with whether it was given.
type HeadSize = (&'static str, bool);

/// The sizes only a counterbore takes.
fn counterbore_sizes(args: &HoleArgs) -> [HeadSize; 2] {
    [
        ("counterbore_diameter", args.counterbore_diameter.is_some()),
        ("counterbore_depth", args.counterbore_depth.is_some()),
    ]
}

/// The sizes only a countersink takes.
fn countersink_sizes(args: &HoleArgs) -> [HeadSize; 2] {
    [
        ("countersink_diameter", args.countersink_diameter.is_some()),
        ("countersink_angle", args.countersink_angle.is_some()),
    ]
}

/// The arguments only a tapped hole takes.
fn thread_sizes(args: &HoleArgs) -> [HeadSize; 5] {
    [
        ("standard", args.standard.is_some()),
        ("size", args.size.is_some()),
        ("thread_depth", args.thread_depth.is_some()),
        ("left_handed", args.left_handed.is_some()),
        ("physical_thread", args.physical_thread.is_some()),
    ]
}

/// The names of the sizes in `foreign` that were given.
fn given(foreign: &[HeadSize]) -> Vec<&'static str> {
    foreign.iter().filter(|size| size.1).map(|size| size.0).collect()
}

/// Refuse the sizes of another kind that were given for a `kind` hole.
fn refuse_foreign(kind: &str, foreign: &[HeadSize]) -> Result<(), String> {
    let extra = given(foreign);
    if extra.is_empty() {
        return Ok(());
    }
    Err(format!(
        "`{}` given for a {kind} hole, which does not take it; leave it out or change `kind`.",
        extra.join("`, `")
    ))
}

/// A counterbore's sizes in metres; both are needed.
fn counterbore_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    let foreign = [countersink_sizes(args).as_slice(), thread_sizes(args).as_slice()].concat();
    refuse_foreign("counterbore", &foreign)?;
    let (Some(diameter), Some(depth)) = (args.counterbore_diameter, args.counterbore_depth) else {
        return Err(NO_COUNTERBORE.to_owned());
    };
    let diameter = length(diameter, units, "counterbore_diameter")?;
    let depth = length(depth, units, "counterbore_depth")?;
    Ok(HoleKind::Counterbore { diameter, depth })
}

/// A countersink's diameter in metres and its angle, 82 degrees when not given.
fn countersink_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    let foreign = [counterbore_sizes(args).as_slice(), thread_sizes(args).as_slice()].concat();
    refuse_foreign("countersink", &foreign)?;
    let Some(diameter) = args.countersink_diameter else {
        return Err(NO_COUNTERSINK.to_owned());
    };
    let diameter = length(diameter, units, "countersink_diameter")?;
    let angle_deg = args.countersink_angle.unwrap_or(COUNTERSINK_ANGLE_DEFAULT_DEG);
    Ok(HoleKind::Countersink { diameter, angle_deg })
}

/// A counterdrill's two sizes in metres, named as a counterbore's, and the angle of its cone,
/// 118 degrees when not given.
fn counterdrill_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    let countersink = [("countersink_diameter", args.countersink_diameter.is_some())];
    let foreign = [countersink.as_slice(), thread_sizes(args).as_slice()].concat();
    refuse_foreign("counterdrill", &foreign)?;
    let (Some(diameter), Some(depth)) = (args.counterbore_diameter, args.counterbore_depth) else {
        return Err(NO_COUNTERDRILL.to_owned());
    };
    let diameter = length(diameter, units, "counterbore_diameter")?;
    let depth = length(depth, units, "counterbore_depth")?;
    let angle_deg = args.countersink_angle.unwrap_or(COUNTERDRILL_ANGLE_DEFAULT_DEG);
    Ok(HoleKind::Counterdrill { diameter, depth, angle_deg })
}

/// A standard or size, trimmed; `missing` when it was not given or is blank.
fn thread_text(text: Option<&str>, missing: &str) -> Result<String, String> {
    match text.map(str::trim) {
        Some(trimmed) if !trimmed.is_empty() => Ok(trimmed.to_owned()),
        _ => Err(missing.to_owned()),
    }
}

/// A tapped hole's thread: no counterbore or countersink and no diameter, a standard and a
/// size, the thread's depth in metres (the full depth when not given), its hand and whether it
/// is modelled.
fn tapped_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    let heads = given(&[counterbore_sizes(args), countersink_sizes(args)].concat());
    if !heads.is_empty() {
        return Err(format!(
            "A tapped hole cannot also be counterbored or countersunk yet: leave out `{}`, or \
             give `kind` \"counterbore\" or \"countersink\" for a hole without a thread.",
            heads.join("`, `")
        ));
    }
    if args.diameter.is_some() {
        return Err(TAPPED_DIAMETER.to_owned());
    }
    let standard = thread_text(args.standard.as_deref(), NO_STANDARD)?;
    let size = thread_text(args.size.as_deref(), NO_SIZE)?;
    let depth = match args.thread_depth {
        Some(depth) => ThreadDepth::Finite(length(depth, units, "thread_depth")?),
        None => ThreadDepth::Full,
    };
    let left_handed = args.left_handed.unwrap_or(false);
    let physical = args.physical_thread.unwrap_or(false);
    Ok(HoleKind::Tapped(Thread { standard, size, depth, left_handed, physical }))
}

/// The kind of hole `args` ask for, with its sizes in metres. Only a tapered hole takes
/// `taper` and `diameter_at`.
fn hole_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    let word = args.kind.as_deref().unwrap_or("simple").trim().to_lowercase();
    let kind = match word.as_str() {
        "simple" => {
            let heads = [counterbore_sizes(args), countersink_sizes(args)].concat();
            refuse_foreign("simple", &[heads.as_slice(), thread_sizes(args).as_slice()].concat())?;
            Ok(HoleKind::Simple)
        }
        "counterbore" => counterbore_kind(args, units),
        "countersink" => countersink_kind(args, units),
        "counterdrill" => counterdrill_kind(args, units),
        "tapered" => return tapered_kind(args),
        tapped if TAPPED_WORDS.contains(&tapped) => tapped_kind(args, units),
        other => Err(format!(
            "`kind` is \"{}\"; give \"simple\", \"counterbore\", \"countersink\", \
             \"counterdrill\", \"tapped\" or \"tapered\".",
            safe_text(other, 40)
        )),
    }?;
    refuse_foreign(kind.label(), &taper_sizes(args))?;
    Ok(kind)
}

/// The shape of every hole: a tapped hole's from its thread, any other from its `diameter`.
/// `site` is the document and the planes `se_plane` made, for a from/to extent.
fn hole_shape(
    args: &HoleArgs,
    units: Units,
    site: (DocId, &[MadePlane]),
) -> Result<HoleShape, String> {
    let kind = hole_kind(args, units)?;
    let extent = hole_extent(args, units, site)?;
    if let HoleKind::Tapped(thread) = kind {
        return Ok(HoleShape::tapped(thread, extent));
    }
    let diameter = args.diameter.ok_or_else(|| NO_DIAMETER.to_owned())?;
    let diameter = length(diameter, units, "diameter")?;
    Ok(HoleShape { diameter, kind, extent })
}

/// The side the holes go into: `side`, or "right" when it is left out. A hole between two
/// planes takes none, so a `side` given with them is refused as for an extrusion.
fn hole_side(extent: HoleExtent, side: Option<SideArg>) -> Result<Side, String> {
    match (extent, side) {
        (HoleExtent::FromTo { .. }, Some(_)) => Err(side_between("hole")),
        (_, side) => Ok(side.map_or(Side::Right, SideArg::side)),
    }
}

/// `se_hole`'s checks when no plane `se_plane` made is known (see [`prepare_hole_on`], which
/// the server calls).
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_hole(args: &HoleArgs, registered: &Registered) -> Result<HoleSpec, String> {
    prepare_hole_on(args, registered, &[])
}

/// `se_hole`'s checks: the id, the kind with its own sizes, exactly one extent (planes of the
/// document: a base plane or one of `planes`, the planes `se_plane` made), the side (none
/// between two planes), the options, and the centres and sizes converted to metres and
/// checked against each other.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_hole_on(
    args: &HoleArgs,
    registered: &Registered,
    planes: &[MadePlane],
) -> Result<HoleSpec, String> {
    let document = document_id(&args.document, registered)?;
    check_count(args.at.len())?;
    let units = args.units.units();
    let shape = hole_shape(args, units, (document, planes))?;
    let options = hole_options(args, units)?;
    let metres = units.metres();
    let centres = args.at.iter().map(|c| Point { x: c.x * metres, y: c.y * metres }).collect();
    let side = hole_side(shape.extent, args.side)?;
    HoleSpec { document, plane: args.plane, side, centres, shape, options, units }.checked()
}

mod extent;
mod options;
mod taper;
mod text;
mod tolerances;

#[cfg(test)]
mod tests;
