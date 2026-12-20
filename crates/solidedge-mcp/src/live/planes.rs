// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plane tool's arguments, checks and text: `se_plane` (offered only in `full` mode), and
//! the `plane` argument of `se_sketch`, which names a base reference plane by number or a
//! plane `se_plane` made by id. Everything here runs without Solid Edge: the server calls
//! [`prepare_plane`] first (a dry run stops after it) and renders the backend's answer with
//! [`plane_text`], which is an error when the plane did not read back as a real one.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{SketchArgs, UnitsArg, document_id, dry_run_text, elements_in_metres};
use super::variable_set::dimension_names;
use super::{quoted_name, safe_text};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::hole::in_units;
use crate::backend::modeling::plane::{
    MadePlane, PlaneDone, PlaneId, PlaneParent, PlaneSite, PlaneSpec,
};
use crate::backend::modeling::{DocId, MAX_ELEMENTS, Point, Registered, SketchSpec};

/// The most characters of a plane's name or id shown in a text.
const MAX_SHOWN_CHARS: usize = 100;
/// The most characters of a refusal shown in a text.
const MAX_REASON_CHARS: usize = 300;
/// What a plane argument takes, for the refusals.
const PLANE_FORMS: &str = "give 1, 2 or 3 (a base reference plane) or the id of a plane \
    se_plane made, like plane-1";

/// The most characters of a plane id as given, spaces around it included.
const MAX_PLANE_ID_CHARS: usize = 32;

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
    /// The plane the new one is parallel to: a base reference plane (1, 2 or 3) or the id of
    /// a plane this tool made, e.g. "plane-1".
    pub from: PlaneArg,
    /// The distance from that plane, not zero: positive to its right side (where an extrusion
    /// with `side` "right" goes), negative to its left.
    pub offset: f64,
    /// The unit of `offset`: "in" or "mm".
    pub units: UnitsArg,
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

/// `se_plane`'s checks: the document, the parent plane, the offset and the name. `planes` are
/// the planes `se_plane` made so far.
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
    PlaneSpec::new(document, site, (args.offset, args.units.units()))?.named(args.name.as_deref())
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
    let spec = SketchSpec::new(doc, site.base, elements, axis)?;
    let spec = spec.with_equal(equal)?.with_names(names)?;
    Ok(match site.parent {
        PlaneParent::Made(id) => spec.on_made(id),
        PlaneParent::Base(_) => spec,
    })
}

/// Where the plane of `spec` lies, e.g. `50 mm to the right of reference plane 1`; a made
/// parent is followed by the base plane it is parallel to.
fn place_words(spec: &PlaneSpec) -> String {
    let distance = in_units(spec.distance(), spec.units);
    let parallel = match spec.from {
        PlaneParent::Made(_) => format!(" (parallel to reference plane {})", spec.base),
        PlaneParent::Base(_) => String::new(),
    };
    format!("{distance} to the {} of {}{parallel}", spec.side_word(), spec.from)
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
    out.push_str(&name_lines(spec, done));
    let _ = writeln!(out, "Next: se_sketch with plane \"{id}\".");
    Ok(out)
}

#[cfg(test)]
mod tests;
