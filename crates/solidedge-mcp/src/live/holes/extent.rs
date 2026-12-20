// SPDX-License-Identifier: MIT OR Apache-2.0
//! The extent of `se_hole`: exactly one of `depth`, `through_all`, `through_next` and
//! `from_plane` with `to_plane`. The two planes are taken as `se_extrude` takes them, with the
//! same refusals (`plane_pair`, `HoleExtent::from_to`).

use super::HoleArgs;
use crate::backend::modeling::hole::HoleExtent;
use crate::backend::modeling::plane::MadePlane;
use crate::backend::modeling::{DocId, Units, length};
use crate::live::modeling::plane_pair;

/// Refusals of `se_hole`'s extent.
const SEVERAL_EXTENTS: &str = "Give only one of `depth`, `through_all: true`, \
    `through_next: true` and `from_plane` with `to_plane`.";
/// See [`SEVERAL_EXTENTS`].
const NO_EXTENT: &str = "Give the hole's depth as `depth`, or `through_all: true`, or \
    `through_next: true`, or `from_plane` with `to_plane`.";
/// See [`SEVERAL_EXTENTS`].
const BOTTOM_NEEDS_DEPTH: &str = "`bottom_angle` is for a hole with a `depth`; a through-all or \
    through-next hole has no bottom, and one between two planes ends flat on a plane. Leave it \
    out, or give `depth` instead.";

/// How far the hole goes: exactly one of `depth`, `through_all`, `through_next` and
/// `from_plane` with `to_plane`. `site` is the document and the planes `se_plane` made: a
/// plane is a base plane or one of those, in that document.
pub(super) fn hole_extent(
    args: &HoleArgs,
    units: Units,
    site: (DocId, &[MadePlane]),
) -> Result<HoleExtent, String> {
    // A bottom angle of zero is a flat bottom, as when it is left out.
    let bottom_angle_deg = args.bottom_angle.filter(|angle| *angle != 0.0);
    let through_all = args.through_all == Some(true);
    let through_next = args.through_next == Some(true);
    let between = args.from_plane.is_some() || args.to_plane.is_some();
    let given = [args.depth.is_some(), through_all, through_next, between];
    match given.into_iter().filter(|asked| *asked).count() {
        0 => return Err(NO_EXTENT.to_owned()),
        1 => {}
        _ => return Err(SEVERAL_EXTENTS.to_owned()),
    }
    if let Some(depth) = args.depth {
        let depth = length(depth, units, "depth")?;
        return Ok(HoleExtent::Finite { depth, bottom_angle_deg });
    }
    if bottom_angle_deg.is_some() {
        return Err(BOTTOM_NEEDS_DEPTH.to_owned());
    }
    if through_all {
        return Ok(HoleExtent::ThroughAll);
    }
    if through_next {
        return Ok(HoleExtent::ThroughNext);
    }
    let (from, to) = plane_pair((args.from_plane.as_ref(), args.to_plane.as_ref()), site)?;
    HoleExtent::from_to(from, to)
}
