// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plane tool's arguments, checks and text: `se_plane` (offered only in `full` mode), with
//! `offset` and `units` for a parallel plane or `angle` and `pivot` for an angled one, and
//! the `plane` argument of `se_sketch`, which names a base reference plane by number or a
//! plane `se_plane` made by id. Everything here runs without Solid Edge: the server calls
//! [`prepare_plane`] first (a dry run stops after it) and renders the backend's answer with
//! [`plane_text`], which is an error when the plane did not read back as a real one. The lines
//! a sketch on a made plane adds to its answer (how it is located, and its frame) are
//! `frame_lines`.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{SketchArgs, UnitsArg, document_id, dry_run_text, elements_in_metres};
use super::variable_set::dimension_names;
use super::{quoted_name, safe_text};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::hole::in_units;
use crate::backend::modeling::plane::{
    MadePlane, PlaneDone, PlaneId, PlaneParent, PlanePlacement, PlaneSite, PlaneSpec, SketchFrame,
};
use crate::backend::modeling::{
    DocId, MAX_ELEMENTS, Point, Registered, SketchDone, SketchSpec, Units,
};

/// The most characters of a plane's name or id shown in a text.
const MAX_SHOWN_CHARS: usize = 100;
/// The most characters of a refusal shown in a text.
const MAX_REASON_CHARS: usize = 300;
/// What a plane argument takes, for the refusals.
const PLANE_FORMS: &str = "give 1, 2 or 3 (a base reference plane) or the id of a plane \
    se_plane made, like plane-1";

/// The most characters of a plane id as given, spaces around it included.
const MAX_PLANE_ID_CHARS: usize = 32;
/// Decimals shown of each component of a plane's normal, and of a sketch's frame (its
/// directions, and its origin in millimetres).
const NORMAL_DECIMALS: usize = 4;

/// The refusal of `offset` given with `angle` or `pivot`.
const BOTH_GIVEN: &str = "`offset` cannot go with `angle` or `pivot`: give `offset` with \
    `units` for a plane parallel to `from`, or `angle` (degrees) with `pivot` for a plane at an \
    angle to it.";
/// The refusal of neither `offset` nor `angle`.
const NEITHER_GIVEN: &str = "Neither `offset` nor `angle` was given: give `offset` with `units` \
    for a plane parallel to `from`, or `angle` (degrees) with `pivot` for a plane at an angle to \
    it.";
/// The refusal of `offset` without `units`.
const UNITS_NEEDED: &str = "`offset` needs `units`: \"in\" or \"mm\".";
/// The refusal of `units` with `angle`.
const UNITS_WITH_ANGLE: &str =
    "`units` goes with `offset` only; `angle` is in degrees, so leave `units` out.";
/// The refusal of `angle` without `pivot`.
const PIVOT_NEEDED: &str = "`angle` needs `pivot`: 1, 2 or 3 (a base reference plane) or the id \
    of a plane se_plane made, whose line with `from` the new plane turns about.";
/// The refusal of `pivot` without `angle`.
const ANGLE_NEEDED: &str = "`pivot` goes with `angle` only: give `angle` in degrees, or leave \
    `pivot` out for a plane parallel to `from`.";

/// A reference plane: a base plane by number, or a plane `se_plane` made by id.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PlaneArg {
    /// A base reference plane: 1, 2 or 3.
    Base(u8),
    /// The id of a plane se_plane made, e.g. "plane-1".
    Made(String),
}

/// Input of `se_plane`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PlaneArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The plane the new one is placed against: a base reference plane (1, 2 or 3) or the id
    /// of a plane this tool made, e.g. "plane-1".
    pub from: PlaneArg,
    /// For a plane parallel to `from`: the distance from it, not zero, with `units`: positive
    /// to its right side (where an extrusion with `side` "right" goes), negative to its left.
    /// Give `offset` or `angle`, not both.
    pub offset: Option<f64>,
    /// The unit of `offset`: "in" or "mm". Only with `offset`.
    pub units: Option<UnitsArg>,
    /// For a plane at an angle to `from`: the angle in degrees, more than -360 and less than
    /// 360, not 0 or 180, with `pivot`. The plane turns about the line where `from` meets
    /// `pivot`: positive turns its normal from the normal of `from` towards the normal of
    /// `pivot`, negative the other way.
    pub angle: Option<f64>,
    /// With `angle`: the plane whose line with `from` the new plane turns about, a base
    /// reference plane (1, 2 or 3) or the id of a plane this tool made; not `from` itself and
    /// not parallel to it.
    pub pivot: Option<PlaneArg>,
    /// A name for the plane, at most 64 characters, e.g. "Top of post". Without one Solid
    /// Edge names it itself.
    #[schemars(length(min = 1, max = 64))]
    pub name: Option<String>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// The plane `arg` names in `document`, with the base plane it is or is parallel to. `what`
/// is the argument's name; `planes` are the planes `se_plane` made. Also the planes of a
/// from/to extrusion.
pub(super) fn plane_site(
    arg: &PlaneArg,
    what: &str,
    (document, planes): (DocId, &[MadePlane]),
) -> Result<PlaneSite, String> {
    match arg {
        PlaneArg::Base(number) => PlaneSite::of_base(*number)
            .ok_or_else(|| format!("`{what}` is {number}; {PLANE_FORMS}.")),
        PlaneArg::Made(text) => {
            let id = Some(text).filter(|t| t.len() <= MAX_PLANE_ID_CHARS);
            let Some(id) = id.and_then(|t| PlaneId::parse(t)) else {
                let shown = safe_text(text, MAX_SHOWN_CHARS);
                return Err(format!("`{what}` is \"{shown}\"; {PLANE_FORMS}."));
            };
            PlaneSite::made(id, document, planes)
        }
    }
}

/// How the arguments place the new plane against `from`.
enum Asked<'a> {
    /// `offset` in `units`: a parallel plane.
    Offset(f64, UnitsArg),
    /// `angle` in degrees about the line where `from` meets `pivot`.
    Angle(f64, &'a PlaneArg),
}

/// The way `args` place the plane: exactly one of `offset` (with `units`) and `angle` (with
/// `pivot`).
fn asked(args: &PlaneArgs) -> Result<Asked<'_>, String> {
    let refusal = match (args.offset, args.units, args.angle, args.pivot.as_ref()) {
        (Some(offset), Some(units), None, None) => return Ok(Asked::Offset(offset, units)),
        (None, None, Some(angle), Some(pivot)) => return Ok(Asked::Angle(angle, pivot)),
        (Some(_), _, Some(_), _) | (Some(_), _, _, Some(_)) => BOTH_GIVEN,
        (Some(_), None, None, None) => UNITS_NEEDED,
        (None, Some(_), Some(_), _) => UNITS_WITH_ANGLE,
        (None, _, Some(_), None) => PIVOT_NEEDED,
        (None, _, None, Some(_)) => ANGLE_NEEDED,
        (None, _, None, None) => NEITHER_GIVEN,
    };
    Err(refusal.to_owned())
}

/// `se_plane`'s checks: the document, the parent plane, the offset or the angle and its
/// pivot, and the name. `planes` are the planes `se_plane` made so far.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_plane(
    args: &PlaneArgs,
    registered: &Registered,
    planes: &[MadePlane],
) -> Result<PlaneSpec, String> {
    let document = document_id(&args.document, registered)?;
    let site = plane_site(&args.from, "from", (document, planes))?;
    let spec = match asked(args)? {
        Asked::Offset(offset, units) => PlaneSpec::new(document, site, (offset, units.units()))?,
        Asked::Angle(angle, pivot) => {
            let pivot = plane_site(pivot, "pivot", (document, planes))?;
            PlaneSpec::angled(document, site, (angle, pivot))?
        }
    };
    spec.named(args.name.as_deref())
}

/// `se_sketch`'s checks: the id, the plane (a base plane or one of `planes`, the planes
/// `se_plane` made), and the geometry converted to metres.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_sketch_on(
    args: &SketchArgs,
    registered: &Registered,
    planes: &[MadePlane],
) -> Result<SketchSpec, String> {
    let doc = document_id(&args.document, registered)?;
    if args.elements.len() > MAX_ELEMENTS {
        return Err(format!(
            "{} elements given; a sketch takes at most {MAX_ELEMENTS}.",
            args.elements.len()
        ));
    }
    let site = plane_site(&args.plane, "plane", (doc, planes))?;
    let m = args.units.units().metres();
    let p = |x: f64, y: f64| Point { x: x * m, y: y * m };
    let elements = elements_in_metres(&args.elements, args.units.units());
    let axis = args.axis.map(|a| (p(a.x1, a.y1), p(a.x2, a.y2)));
    let equal = args.equal.as_deref().unwrap_or_default();
    if equal.len() > MAX_ELEMENTS {
        return Err(format!(
            "{} `equal` pairs given; a sketch takes at most {MAX_ELEMENTS}.",
            equal.len()
        ));
    }
    let names = dimension_names(args.dimension_names.as_deref())?;
    let spec = match (site.parent, site.base) {
        (_, Some(base)) => SketchSpec::new(doc, base, elements, axis)?,
        (PlaneParent::Made(id), None) => SketchSpec::on_angled(doc, id, (elements, axis))?,
        (PlaneParent::Base(number), None) => {
            return Err(format!("`plane` is {number}; {PLANE_FORMS}."));
        }
    };
    let spec = spec.with_equal(equal)?.with_names(names)?;
    Ok(match site.parent {
        PlaneParent::Made(id) => spec.on_made(id),
        PlaneParent::Base(_) => spec,
    })
}

/// Where the plane of `spec` lies, e.g. `50 mm to the right of reference plane 1`, where a
/// made parent is followed by the base plane it is parallel to, or `30 degrees from reference
/// plane 1 about its line with reference plane 2`.
fn place_words(spec: &PlaneSpec) -> String {
    match spec.place {
        PlanePlacement::Offset { units, .. } => {
            let distance = in_units(spec.amount(), units);
            let parallel = match (spec.from, spec.base) {
                (PlaneParent::Made(_), Some(base)) => {
                    format!(" (parallel to reference plane {base})")
                }
                (PlaneParent::Made(_), None) => " (an angled plane)".to_owned(),
                (PlaneParent::Base(_), _) => String::new(),
            };
            format!("{distance} to the {} of {}{parallel}", spec.side_word(), spec.from)
        }
        PlanePlacement::Angle { degrees, pivot } => {
            format!("{degrees} degrees from {} about its line with {pivot}", spec.from)
        }
    }
}

/// One component of a normal or a frame, with at most [`NORMAL_DECIMALS`] decimals and no trailing
/// zeros, e.g. `0.866` or `0`.
fn component(value: f64) -> String {
    let text = format!("{value:.NORMAL_DECIMALS$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

/// The line with an angled plane's normal, e.g. `Normal: 0.5, 0, 0.866.`, so the caller can
/// check the side; nothing for a parallel plane.
fn normal_line(spec: &PlaneSpec, done: &PlaneDone) -> String {
    match (done.normal, spec.is_angled()) {
        (Some(normal), _) => {
            let parts: Vec<String> = normal.iter().map(|v| component(*v)).collect();
            format!("Normal: {}.\n", parts.join(", "))
        }
        (None, true) => "Normal: not answered.\n".to_owned(),
        (None, false) => String::new(),
    }
}

/// Three components as `(a, b, c)`, each as [`component`] shows it.
fn triple(values: [f64; 3]) -> String {
    let parts: Vec<String> = values.iter().map(|v| component(*v)).collect();
    format!("({})", parts.join(", "))
}

/// The lines of a sketch on a made plane: how it is located when it got construction lines,
/// and its frame when it was read, e.g. `Sketch axes in the part: origin (0, 0, 0) mm; x along
/// (0, -1, 0); y along (0.866, 0, -0.5).`; nothing for a sketch with neither.
pub(super) fn frame_lines(done: &SketchDone) -> String {
    let mut out = String::new();
    if done.constraints.construction_axes {
        out.push_str(
            "The sketch is located against two fixed construction lines through its origin, \
             along its x and y axes.\n",
        );
    }
    if let Some(SketchFrame { origin, x, y }) = done.frame {
        let millimetres = origin.map(|v| v / Units::Millimetre.metres());
        let _ = writeln!(
            out,
            "Sketch axes in the part: origin {} mm; x along {}; y along {}.",
            triple(millimetres),
            triple(x),
            triple(y)
        );
    }
    out
}

/// The text of a dry run.
#[must_use]
pub fn plane_dry_run(spec: &PlaneSpec) -> String {
    let named = spec
        .name
        .as_deref()
        .map(|n| format!(", named \"{}\"", safe_text(n, MAX_SHOWN_CHARS)))
        .unwrap_or_default();
    dry_run_text(&format!(
        "a reference plane would be added to {}, {}{named}.",
        spec.document,
        place_words(spec)
    ))
}

/// What was read back from the new plane: its status and whether it is global.
fn read_back_words(done: &PlaneDone) -> String {
    let status = match done.status.map(FeatureStatus::from_raw) {
        Some(FeatureStatus::Ok) => "OK".to_owned(),
        Some(other) => format!("{other:?}").to_lowercase(),
        None => "unknown".to_owned(),
    };
    let global = match done.global {
        Some(true) => "global",
        Some(false) => "not global (a hidden local plane)",
        None => "not known to be global",
    };
    format!("status {status}, {global}")
}

/// The lines about the name asked for: refused, or read back as something else.
fn name_lines(spec: &PlaneSpec, done: &PlaneDone) -> String {
    let Some(asked) = spec.name.as_deref() else { return String::new() };
    let asked_shown = safe_text(asked, MAX_SHOWN_CHARS);
    if let Some(why) = &done.name_refused {
        let why = safe_text(why, MAX_REASON_CHARS);
        return format!(
            "Solid Edge refused the name \"{asked_shown}\" ({why}); the plane keeps its own.\n"
        );
    }
    if done.name.as_deref() == Some(asked) {
        return String::new();
    }
    format!(
        "The name \"{asked_shown}\" was put, but the plane's name reads {}.\n",
        quoted_name(done.name.as_deref())
    )
}

/// `se_plane`'s text, an error when the plane did not read back as a real one.
///
/// # Errors
///
/// The text of an error result.
pub fn plane_text(spec: &PlaneSpec, done: &PlaneDone) -> Result<String, String> {
    let (place, read) = (place_words(spec), read_back_words(done));
    let Some(id) = done.id else {
        let removal = match &done.removal {
            Some(Ok(())) => "was deleted again".to_owned(),
            Some(Err(why)) => {
                format!("could not be deleted ({})", safe_text(why, MAX_REASON_CHARS))
            }
            None => "stays in the document".to_owned(),
        };
        return Err(format!(
            "The plane {place} in {} did not read back as a real reference plane: {read}. It \
             was not registered and {removal}.\n",
            spec.document
        ));
    };
    let count = |n: Option<i64>| n.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
    let mut out = format!(
        "Plane {id}, named {}, added to {}: {place}.\n",
        quoted_name(done.name.as_deref()),
        spec.document
    );
    let _ = writeln!(
        out,
        "Read back: made as {}, {read}. Reference planes: {} before, {} after.",
        quoted_name(done.made_name.as_deref()),
        count(done.count_before),
        count(done.count_after)
    );
    out.push_str(&normal_line(spec, done));
    out.push_str(&name_lines(spec, done));
    let _ = writeln!(out, "Next: se_sketch with plane \"{id}\".");
    Ok(out)
}

#[cfg(test)]
mod tests;
