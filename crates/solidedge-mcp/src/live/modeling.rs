// SPDX-License-Identifier: MIT OR Apache-2.0
//! The modeling tools' arguments, checks and text: `se_part_new`, `se_sketch`, `se_extrude`
//! and `se_revolve` (offered only in `full` mode). Everything here runs without Solid Edge:
//! the server calls the `prepare_*` functions first (a dry run stops after them) and renders
//! the backend's answer with the `*_text` functions.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::safe_text;
use super::selection::type_text;
use super::variable_set::{DimensionNameArg, dimension_names, names_summary, names_text};
use crate::backend::constraints::{self, ConstraintReport, DIM_DRIVEN, DIM_DRIVING};
use crate::backend::modeling::{
    DocId, Element, ExtrudeSpec, FeatureDone, Leftover, MAX_DOCUMENTS, MAX_ELEMENTS, Needs,
    NewPart, Point, Registered, RevolveSpec, Side, SketchDone, SketchId, SketchSpec, Units, angle,
};
use crate::backend::{FeatureStatus, ModelingMode};

pub use self::extent::extrude_dry_run;
pub(super) use self::extent::{ExtentArgs, NEEDS_MATERIAL_AHEAD, chosen_extent};

/// Cubic inches per cubic metre.
pub(super) const CUBIC_INCHES_PER_M3: f64 = 61_023.744_094_732_3;

/// A length unit argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UnitsArg {
    /// Inches.
    In,
    /// Millimetres.
    Mm,
}

impl UnitsArg {
    pub(super) fn units(self) -> Units {
        match self {
            Self::In => Units::Inch,
            Self::Mm => Units::Millimetre,
        }
    }
}

/// The side of the profile plane a feature goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SideArg {
    /// The plane's right (positive) side, `igRight` (the default).
    Right,
    /// The left side, `igLeft`.
    Left,
    /// Half to each side, `igSymmetric`.
    Symmetric,
}

impl SideArg {
    pub(super) fn side(self) -> Side {
        match self {
            Self::Right => Side::Right,
            Self::Left => Side::Left,
            Self::Symmetric => Side::Symmetric,
        }
    }
}

/// One sketch element, in the sketch's `units`, in the plane's 2-D coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ElementArg {
    /// A line from (x1, y1) to (x2, y2).
    Line {
        /// Start x.
        x1: f64,
        /// Start y.
        y1: f64,
        /// End x.
        x2: f64,
        /// End y.
        y2: f64,
    },
    /// An arc around (xc, yc) from (xs, ys) to (xe, ye), counter-clockwise.
    Arc {
        /// Centre x.
        xc: f64,
        /// Centre y.
        yc: f64,
        /// Start x.
        xs: f64,
        /// Start y.
        ys: f64,
        /// End x.
        xe: f64,
        /// End y.
        ye: f64,
    },
    /// A circle around (xc, yc) with radius r.
    Circle {
        /// Centre x.
        xc: f64,
        /// Centre y.
        yc: f64,
        /// Radius.
        r: f64,
    },
}

/// Two points of an axis of revolution.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
pub struct AxisArg {
    /// First point x.
    pub x1: f64,
    /// First point y.
    pub y1: f64,
    /// Second point x.
    pub x2: f64,
    /// Second point y.
    pub y2: f64,
}

/// Input of `se_part_new`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct PartNewArgs {
    /// Check only; create nothing.
    pub dry_run: Option<bool>,
}

/// Input of `se_sketch`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SketchArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The base reference plane, 1, 2 or 3 (RefPlanes.Item; the SDK samples call 1 the top
    /// plane and 3 the front (xz) plane of the default template).
    #[schemars(range(min = 1, max = 3))]
    pub plane: u8,
    /// The unit of every coordinate and radius: "in" or "mm".
    pub units: UnitsArg,
    /// Lines, arcs and circles (at most 64) forming closed loops: every line or arc end must
    /// meet exactly one other end.
    #[schemars(length(min = 1, max = 64))]
    pub elements: Vec<ElementArg>,
    /// An axis of revolution, for a later se_revolve: two points in the plane.
    pub axis: Option<AxisArg>,
    /// Pairs of elements to make equal, numbered from 1 in the order given: two lines (equal
    /// length) or two circles or arcs (equal radius), e.g. [[1, 3]].
    #[schemars(length(max = 64))]
    pub equal: Option<Vec<[usize; 2]>>,
    /// Names, and optional formulas, for dimensions: the length of a line, the diameter of a
    /// circle or the radius of an arc, e.g. [{"element": 1, "kind": "diameter", "name":
    /// "TubeOD", "formula": "Width"}]. A named line keeps its length when its loop can do
    /// without another one.
    #[schemars(length(max = 64))]
    pub dimension_names: Option<Vec<DimensionNameArg>>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// Input of `se_extrude`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ExtrudeArgs {
    /// The document id, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The sketch id se_sketch returned, e.g. "sketch-1".
    #[schemars(length(max = 32))]
    pub sketch: String,
    /// The extrusion distance, above zero; give this, `through_all` or `through_next`.
    pub distance: Option<f64>,
    /// The unit of `distance`: "in" or "mm".
    pub units: Option<UnitsArg>,
    /// true: extrude through the whole body ahead of the profile, to the "left" or "right"
    /// side only. Not for the first feature of a part.
    pub through_all: Option<bool>,
    /// true: extrude to the next face of the body ahead of the profile, to the "left" or
    /// "right" side only. Not for the first feature of a part.
    pub through_next: Option<bool>,
    /// "right" (default), "left" or, for a `distance`, "symmetric" (half to each side).
    pub side: Option<SideArg>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// Input of `se_revolve`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RevolveArgs {
    /// The document id, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The sketch id; the sketch must have an axis.
    #[schemars(length(max = 32))]
    pub sketch: String,
    /// The angle in degrees, above 0 and at most 360.
    pub angle_deg: f64,
    /// "right" (default), "left" or "symmetric" (half to each side).
    pub side: Option<SideArg>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// A registered document id that names a part, or the error text.
pub(super) fn document_id(text: &str, registered: &Registered) -> Result<DocId, String> {
    document_id_for(text, registered, Needs::Part)
}

/// A registered document id of a kind `needs` takes, or the error text.
pub(super) fn document_id_for(
    text: &str,
    registered: &Registered,
    needs: Needs,
) -> Result<DocId, String> {
    let shown = safe_text(text, 40);
    let Some(id) = DocId::parse(text) else {
        return Err(format!(
            "`document` is \"{shown}\"; give an id se_part_new returned, like doc-1."
        ));
    };
    if !registered.has_document(id) {
        return Err(format!(
            "No document {id} was created in this session (known: {}). The modeling tools work \
             only on documents se_part_new created or se_open opened.",
            list(registered.documents.iter().map(ToString::to_string))
        ));
    }
    registered.check_kind(id, needs)?;
    Ok(id)
}

/// A registered sketch id of `doc`, and whether it has an axis; or the error text.
pub(super) fn sketch_id(
    text: &str,
    doc: DocId,
    registered: &Registered,
) -> Result<(SketchId, bool), String> {
    let shown = safe_text(text, 40);
    let Some(id) = SketchId::parse(text) else {
        return Err(format!(
            "`sketch` is \"{shown}\"; give an id se_sketch returned, like sketch-1."
        ));
    };
    match registered.sketch(id) {
        None => Err(format!(
            "No sketch {id} was ended in this session (known: {}).",
            list(registered.sketches.iter().map(|(s, _, _)| s.to_string()))
        )),
        Some((owner, _)) if owner != doc => {
            Err(format!("Sketch {id} belongs to {owner}, not {doc}."))
        }
        Some((_, axis)) => Ok((id, axis)),
    }
}

fn list(ids: impl Iterator<Item = String>) -> String {
    let all: Vec<String> = ids.collect();
    if all.is_empty() { "none".to_owned() } else { all.join(", ") }
}

/// What `se_part_new`'s dry run says would happen. The cap on documents is not refused here:
/// only the real call can tell whether a registered document was closed in Solid Edge, and it
/// drops those before it refuses (issue 60).
#[must_use]
pub fn part_dry_run(registered: &Registered) -> String {
    if registered.documents.len() < MAX_DOCUMENTS {
        return "a new part document would be created.".to_owned();
    }
    format!(
        "a new part document would be created only if one of the {MAX_DOCUMENTS} documents this \
         session holds ({}) was closed in Solid Edge; else the call is refused, so close one \
         with se_close first.",
        list(registered.documents.iter().map(ToString::to_string))
    )
}

/// The elements of a tool call, given in `units`, as elements in metres.
pub(super) fn elements_in_metres(elements: &[ElementArg], units: Units) -> Vec<Element> {
    let m = units.metres();
    let p = |x: f64, y: f64| Point { x: x * m, y: y * m };
    elements
        .iter()
        .map(|e| match *e {
            ElementArg::Line { x1, y1, x2, y2 } => {
                Element::Line { start: p(x1, y1), end: p(x2, y2) }
            }
            ElementArg::Arc { xc, yc, xs, ys, xe, ye } => {
                Element::Arc { centre: p(xc, yc), start: p(xs, ys), end: p(xe, ye) }
            }
            ElementArg::Circle { xc, yc, r } => {
                Element::Circle { centre: p(xc, yc), radius: r * m }
            }
        })
        .collect()
}

/// `se_sketch`'s checks: the id, the plane, and the geometry converted to metres.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_sketch(args: &SketchArgs, registered: &Registered) -> Result<SketchSpec, String> {
    let doc = document_id(&args.document, registered)?;
    if args.elements.len() > MAX_ELEMENTS {
        return Err(format!(
            "{} elements given; a sketch takes at most {MAX_ELEMENTS}.",
            args.elements.len()
        ));
    }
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
    SketchSpec::new(doc, args.plane, elements, axis)?.with_equal(equal)?.with_names(names)
}

/// `se_extrude`'s checks: exactly one of `distance` (with `units`), `through_all` and
/// `through_next`, the last two to one side only.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_extrude(args: &ExtrudeArgs, registered: &Registered) -> Result<ExtrudeSpec, String> {
    let document = document_id(&args.document, registered)?;
    let (sketch, _) = sketch_id(&args.sketch, document, registered)?;
    let (distance, units) = (args.distance, args.units);
    let (through_all, through_next) = (args.through_all, args.through_next);
    let asked = ExtentArgs { distance, units, through_all, through_next };
    let extent = chosen_extent(&asked, "extrusion distance")?;
    let side = args.side.map_or(Side::Right, SideArg::side);
    extent.check_side(side, "extrusion")?;
    Ok(ExtrudeSpec { document, sketch, extent, side })
}

/// `se_revolve`'s checks; the sketch must have an axis.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_revolve(args: &RevolveArgs, registered: &Registered) -> Result<RevolveSpec, String> {
    let document = document_id(&args.document, registered)?;
    let (sketch, axis) = sketch_id(&args.sketch, document, registered)?;
    if !axis {
        return Err(format!(
            "Sketch {sketch} has no axis of revolution; draw a sketch with `axis` for se_revolve."
        ));
    }
    let angle = angle(args.angle_deg)?;
    let side = args.side.map_or(Side::Right, SideArg::side);
    Ok(RevolveSpec { document, sketch, angle, side })
}

/// The text of a dry run.
#[must_use]
pub fn dry_run_text(what: &str) -> String {
    format!("Dry run: {what}\nNothing was sent to Solid Edge and nothing changed.\n")
}

/// The dry-run summary of a sketch.
#[must_use]
pub fn sketch_summary(spec: &SketchSpec) -> String {
    let mut counts = [0usize; 3];
    for e in &spec.elements {
        let slot = match e {
            Element::Line { .. } => 0,
            Element::Arc { .. } => 1,
            Element::Circle { .. } => 2,
        };
        if let Some(c) = counts.get_mut(slot) {
            *c = c.saturating_add(1);
        }
    }
    let [lines, arcs, circles] = counts;
    let plan = constraints::plan(spec);
    let mut out = format!(
        "{} on reference plane {} would get {lines} line(s), {arcs} arc(s) and {circles} \
         circle(s) in {} closed loop(s), {} relation(s) and {} driving dimension(s){}, and end \
         with validation flags {}.",
        spec.document,
        spec.plane,
        spec.loops,
        plan.relations.len(),
        plan.dimensions.len(),
        if spec.axis.is_some() { " and an axis of revolution" } else { "" },
        spec.validation()
    );
    section(&mut out, "Relations", plan.relations.iter().map(|r| r.label(spec)));
    section(
        &mut out,
        "Driving dimensions",
        plan.dimensions.iter().map(constraints::Dimension::label),
    );
    section(&mut out, "Left open by the rules", plan.free.iter().cloned());
    out.push_str(&names_summary(spec, &plan));
    out
}

/// A heading with its count and one line per item; nothing for no items.
fn section(out: &mut String, heading: &str, items: impl ExactSizeIterator<Item = String>) {
    if items.len() == 0 {
        return;
    }
    let _ = write!(out, "\n{heading} ({}):", items.len());
    for item in items {
        let _ = write!(out, "\n- {item}");
    }
}

/// What was added and refused, in words, and whether Solid Edge finds the sketch fully defined.
fn constraint_text(report: &ConstraintReport) -> String {
    let refused = |(label, why): &(String, String)| format!("{label}: {}", safe_text(why, 300));
    let mut out = String::new();
    section(&mut out, "Relations added", report.relations.iter().cloned());
    section(&mut out, "Relations refused", report.relations_refused.iter().map(refused));
    section(
        &mut out,
        "Dimensions added",
        report.dimensions.iter().map(|d| {
            let variable = d
                .variable
                .as_deref()
                .map_or_else(|| "variable unknown".to_owned(), |v| safe_text(v, 100));
            let status = match d.status {
                Some(DIM_DRIVING) => "driving".to_owned(),
                Some(DIM_DRIVEN) => "driven, not driving".to_owned(),
                Some(n) => format!("status {n}, not driving"),
                None => "status unknown".to_owned(),
            };
            let value = d.value.map(|v| format!(" = {v:.9} (m or rad)")).unwrap_or_default();
            format!("{}: {variable}{value}, {status}", d.label)
        }),
    );
    section(&mut out, "Dimensions refused", report.dimensions_refused.iter().map(refused));
    section(&mut out, "Left open by the rules", report.free.iter().cloned());
    out.push_str(&names_text(report));
    out.push_str(match report.under_defined {
        Some(false) => "\nSolid Edge reports the sketch as fully defined.",
        Some(true) => "\nSolid Edge reports the sketch as UNDER-DEFINED: something can still move.",
        None => "\nSolid Edge did not say whether the sketch is fully defined.",
    });
    out
}

/// `se_part_new`'s text.
#[must_use]
pub fn part_text(part: &NewPart) -> String {
    let name = part
        .name
        .as_deref()
        .map_or_else(|| "name unknown".to_owned(), |n| format!("\"{}\"", safe_text(n, 260)));
    let kind = part.kind.map_or_else(|| "type unknown".to_owned(), |k| k.label());
    let mode = match (part.mode_before, part.switched_to_ordered) {
        (_, true) => "ordered (it started synchronous and was switched)".to_owned(),
        (Some(2), false) => "ordered".to_owned(),
        (Some(n), false) => format!("{n} (not ordered; modeling may fail)"),
        (None, false) => "unknown".to_owned(),
    };
    format!(
        "Created a new part document: {} ({name}, {kind}).\nModeling mode: {mode}.\nThis server \
         never saves or closes it.\nNext: se_sketch with document \"{}\".\n",
        part.id, part.id
    )
}

/// `se_sketch`'s text, an error when `Profile.End` refused the profile.
///
/// # Errors
///
/// The text of an error result.
pub fn sketch_text(spec: &SketchSpec, done: &SketchDone) -> Result<String, String> {
    let plane = done
        .plane_name
        .as_deref()
        .map(|n| format!(" (\"{}\")", safe_text(n, 100)))
        .unwrap_or_default();
    let body = format!(
        "reference plane {}{plane} of {}: {} element(s), {} relation(s) and {} dimension(s){}. \
         Profile.End(validation flags {}) returned {}",
        spec.plane,
        spec.document,
        done.elements,
        done.constraints.relations.len(),
        done.constraints.dimensions.len(),
        if done.axis { ", axis of revolution set" } else { "" },
        done.validation,
        done.status
    );
    let constraints = constraint_text(&done.constraints);
    match done.id {
        Some(id) => Ok(format!(
            "Sketch {id} on {body} (valid).{constraints}\nNext: se_extrude or se_revolve with sketch \"{id}\".\n"
        )),
        None => {
            let leftover = done.leftover.as_ref().map_or_else(
                || "the unfinished sketch stays in the document".to_owned(),
                Leftover::clause,
            );
            Err(format!(
                "The profile on {body}: Solid Edge did not accept it as a valid closed profile. \
                 It was not registered; {}.{constraints}\n",
                safe_text(&leftover, 400)
            ))
        }
    }
}

/// `se_extrude` / `se_revolve`'s text: an error when no new entry appeared or its status is
/// not OK.
///
/// # Errors
///
/// The text of an error result.
pub fn feature_text(what: &str, document: DocId, done: &FeatureDone) -> Result<String, String> {
    let count = |n: Option<usize>| n.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
    let mut out = format!(
        "{what} in {document} through {}.\nFeature list: {} entries before, {} after.\n",
        done.method,
        count(done.before),
        count(done.after)
    );
    out.push_str(&extent::extent_line(done));
    let mut ok = true;
    match &done.feature {
        Some(f) => {
            let name = f.name.as_ref().map_or_else(
                || "(no name)".to_owned(),
                |t| format!("\"{}\"", safe_text(&t.text, 100)),
            );
            let status = match f.status {
                Some(FeatureStatus::Ok) => "OK".to_owned(),
                Some(other) => {
                    ok = false;
                    format!("{other:?}").to_lowercase()
                }
                None => {
                    ok = false;
                    "unknown".to_owned()
                }
            };
            let mode = match f.mode {
                Some(ModelingMode::Ordered) => ", ordered",
                Some(ModelingMode::Synchronous) => ", synchronous",
                _ => "",
            };
            let _ = writeln!(
                out,
                "Last entry ({}): {name}, {}, status {status}{mode}.",
                f.position.saturating_add(1),
                type_text(f.type_number)
            );
        }
        None => {
            ok = false;
            out.push_str("The last entry of the feature list could not be read.\n");
        }
    }
    if let (Some(b), Some(a)) = (done.before, done.after)
        && a <= b
    {
        ok = false;
        out.push_str("No new entry appeared in the feature list.\n");
    }
    if let Some(v) = done.volume {
        let (inches, note) = (v * CUBIC_INCHES_PER_M3, done.volume_accuracy.note());
        let _ = writeln!(out, "Body volume: {v:.6e} m^3 ({inches:.6} in^3){note}.");
    }
    if let Some(n) = done.shells {
        let _ = writeln!(
            out,
            "Body shells: {n}{}.",
            if n == 1 { " (one connected solid)" } else { " (not one connected solid)" }
        );
    }
    if ok { Ok(out) } else { Err(out) }
}

mod extent;

#[cfg(test)]
mod tests;
