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
    DocId, Element, ExtrudeSpec, FeatureDone, MAX_DOCUMENTS, MAX_ELEMENTS, NewPart, Point,
    Registered, RevolveSpec, Side, SketchDone, SketchId, SketchSpec, Units, angle, length,
};
use crate::backend::{FeatureStatus, ModelingMode};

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
    /// The extrusion distance, above zero.
    pub distance: f64,
    /// The unit of `distance`: "in" or "mm".
    pub units: UnitsArg,
    /// "right" (default), "left" or "symmetric" (half to each side).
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

/// A registered document id, or the error text.
pub(super) fn document_id(text: &str, registered: &Registered) -> Result<DocId, String> {
    let shown = safe_text(text, 40);
    let Some(id) = DocId::parse(text) else {
        return Err(format!(
            "`document` is \"{shown}\"; give an id se_part_new returned, like doc-1."
        ));
    };
    if !registered.has_document(id) {
        return Err(format!(
            "No document {id} was created in this session (known: {}). The modeling tools work \
             only on documents se_part_new created.",
            list(registered.documents.iter().map(ToString::to_string))
        ));
    }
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

/// `se_part_new`'s check: room in the registry.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_part(registered: &Registered) -> Result<(), String> {
    if registered.documents.len() >= MAX_DOCUMENTS {
        return Err(format!(
            "This session already created {MAX_DOCUMENTS} documents ({}); no more are created.",
            list(registered.documents.iter().map(ToString::to_string))
        ));
    }
    Ok(())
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
    let elements = args
        .elements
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
        .collect();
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

/// `se_extrude`'s checks.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_extrude(args: &ExtrudeArgs, registered: &Registered) -> Result<ExtrudeSpec, String> {
    let document = document_id(&args.document, registered)?;
    let (sketch, _) = sketch_id(&args.sketch, document, registered)?;
    let distance = length(args.distance, args.units.units(), "distance")?;
    let side = args.side.map_or(Side::Right, SideArg::side);
    Ok(ExtrudeSpec { document, sketch, distance, side })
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
        None => Err(format!(
            "The profile on {body}: Solid Edge did not accept it as a valid closed profile. \
             It was not registered; the unfinished profile stays in the document.{constraints}\n"
        )),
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
        let _ = writeln!(out, "Body volume: {v:.6e} m^3 ({:.6} in^3).", v * CUBIC_INCHES_PER_M3);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::features::FeatureInfo;

    fn reg() -> Registered {
        Registered {
            documents: vec![DocId(1), DocId(2)],
            sketches: vec![(SketchId(1), DocId(1), true), (SketchId(2), DocId(1), false)],
        }
    }

    fn sketch_args(elements: Vec<ElementArg>) -> SketchArgs {
        SketchArgs {
            document: "doc-1".into(),
            plane: 3,
            units: UnitsArg::In,
            elements,
            axis: None,
            equal: None,
            dimension_names: None,
            dry_run: Some(true),
        }
    }

    #[test]
    fn sketches_convert_units_and_check_ids() {
        let args = sketch_args(vec![ElementArg::Circle { xc: 1.5, yc: 0.0, r: 0.625 }]);
        let spec = prepare_sketch(&args, &reg()).unwrap();
        let Element::Circle { centre, radius } = spec.elements[0] else { panic!() };
        assert!((centre.x - 0.0381).abs() < 1e-12 && (radius - 0.015_875).abs() < 1e-12);
        let mut mm = args.clone();
        mm.units = UnitsArg::Mm;
        let Element::Circle { radius, .. } = prepare_sketch(&mm, &reg()).unwrap().elements[0]
        else {
            panic!()
        };
        assert!((radius - 0.000_625).abs() < 1e-15);
        for (doc, expected) in [
            ("doc-9", "No document doc-9"),
            ("Part1", "give an id se_part_new returned"),
            ("", "give an id"),
        ] {
            let mut a = args.clone();
            a.document = doc.into();
            assert!(prepare_sketch(&a, &reg()).unwrap_err().contains(expected), "{doc}");
        }
        let empty = Registered::default();
        assert!(prepare_sketch(&args, &empty).unwrap_err().contains("known: none"));
    }

    #[test]
    fn features_check_sketch_ownership_axes_and_ranges() {
        let ex = |doc: &str, sketch: &str, distance: f64| ExtrudeArgs {
            document: doc.into(),
            sketch: sketch.into(),
            distance,
            units: UnitsArg::Mm,
            side: None,
            dry_run: None,
        };
        let spec = prepare_extrude(&ex("doc-1", "sketch-2", 10.0), &reg()).unwrap();
        assert!((spec.distance - 0.01).abs() < 1e-12);
        assert_eq!(spec.side, Side::Right);
        assert!(
            prepare_extrude(&ex("doc-2", "sketch-1", 1.0), &reg())
                .unwrap_err()
                .contains("belongs to doc-1")
        );
        assert!(
            prepare_extrude(&ex("doc-1", "sketch-7", 1.0), &reg())
                .unwrap_err()
                .contains("No sketch")
        );
        assert!(prepare_extrude(&ex("doc-1", "sketch-1", 0.0), &reg()).is_err());
        let rev = |sketch: &str, angle_deg: f64| RevolveArgs {
            document: "doc-1".into(),
            sketch: sketch.into(),
            angle_deg,
            side: Some(SideArg::Symmetric),
            dry_run: None,
        };
        let spec = prepare_revolve(&rev("sketch-1", 90.0), &reg()).unwrap();
        assert_eq!(spec.side, Side::Symmetric);
        assert!(prepare_revolve(&rev("sketch-2", 90.0), &reg()).unwrap_err().contains("no axis"));
        assert!(prepare_revolve(&rev("sketch-1", 0.0), &reg()).is_err());
        assert!(prepare_revolve(&rev("sketch-1", 400.0), &reg()).is_err());
    }

    #[test]
    fn the_registry_cap_is_checked_before_creating() {
        assert!(prepare_part(&reg()).is_ok());
        let full = Registered { documents: (1..=6).map(DocId).collect(), sketches: Vec::new() };
        assert!(prepare_part(&full).unwrap_err().contains("already created 6"));
    }

    #[test]
    fn a_feature_that_is_not_ok_is_an_error() {
        let feature = |status| FeatureInfo {
            position: 1,
            read: true,
            name: Some(crate::backend::Text::new("Revolve 1")),
            type_number: None,
            status: Some(status),
            suppressed: Some(false),
            mode: Some(ModelingMode::Ordered),
        };
        let done = |status, before, after| FeatureDone {
            method: "Models.AddFiniteRevolvedProtrusion",
            before: Some(before),
            after: Some(after),
            feature: Some(feature(status)),
            volume: Some(1.0e-5),
            shells: Some(1),
        };
        let ok = feature_text("Revolve", DocId(1), &done(FeatureStatus::Ok, 1, 2)).unwrap();
        assert!(ok.contains("status OK") && ok.contains("1 entries before, 2 after"), "{ok}");
        assert!(ok.contains("0.610237 in^3"), "{ok}");
        let failed = feature_text("Revolve", DocId(1), &done(FeatureStatus::Failed, 1, 2));
        assert!(failed.unwrap_err().contains("status failed"));
        let same = feature_text("Revolve", DocId(1), &done(FeatureStatus::Ok, 2, 2));
        assert!(same.unwrap_err().contains("No new entry"));
    }
}
