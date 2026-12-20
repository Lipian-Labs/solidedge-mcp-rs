// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sweep tool's arguments, checks and text: `se_sweep` (offered only in `full` mode). It
//! follows the hole tool of [`super::holes`]: the server calls [`prepare_sweep`] first (a dry
//! run stops after it) and renders the backend's answer with [`sweep_text`], which is an
//! error when the sweep is not confirmed.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::holes::volume_words;
use super::modeling::{
    ElementArg, UnitsArg, document_id, dry_run_text, elements_in_metres, feature_text, sketch_id,
};
use super::safe_text;
use crate::backend::modeling::hole::in_units;
use crate::backend::modeling::sweep::{PathInput, SectionSketch, SweepDone, SweepSpec};
use crate::backend::modeling::{DocId, Element, Joint, Registered, SketchId};

/// What a result says about changing the path later.
const NOT_DRIVEN: &str = "The path is not driven by named dimensions yet, so se_variable_set \
    cannot change it.";
/// What a result says about a path with corners.
const MITRED: &str = "The sweep is mitred at a corner, so its volume is not the section's area \
    times the path's length.";
/// What an error result says about a sweep that is in the model but not confirmed.
const NOT_CONFIRMED: &str = "The sweep is not confirmed (see above). It was added and stays in \
    the feature list; check it with se_features and se_view before sweeping again.\n";

/// The path of a sweep: an open chain of lines and arcs on one base reference plane.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PathArgs {
    /// The base reference plane the path lies on, 1, 2 or 3, as for se_sketch.
    #[schemars(range(min = 1, max = 3))]
    pub plane: u8,
    /// Lines and arcs (at most 64, no circles) in the shape se_sketch takes, forming one open
    /// chain: every end meets exactly one other end, except the two free ends, e.g.
    /// [{"type": "line", "x1": 0, "y1": 0, "x2": 30, "y2": 0}, {"type": "arc", "xc": 30,
    /// "yc": 20, "xs": 30, "ys": 0, "xe": 50, "ye": 20}]. An arc runs counter-clockwise from
    /// its start to its end.
    #[schemars(length(min = 1, max = 64))]
    pub elements: Vec<ElementArg>,
}

/// Input of `se_sweep`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SweepArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The section: the id of a sketch se_sketch returned, e.g. "sketch-1", with exactly one
    /// closed loop, drawn around the point where the path starts, on the plane that is
    /// square to the path there.
    #[schemars(length(max = 32))]
    pub section: String,
    /// The path the section is swept along.
    pub path: PathArgs,
    /// The unit of the path's coordinates: "in" or "mm".
    pub units: UnitsArg,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// The section sketch `text` names: registered, of `doc`, with its plane and loops known.
fn section_sketch(
    text: &str,
    doc: DocId,
    (registered, sections): (&Registered, &[SectionSketch]),
) -> Result<SectionSketch, String> {
    let Some(id) = SketchId::parse(text) else {
        return Err(format!(
            "`section` is \"{}\"; give an id se_sketch returned, like sketch-1.",
            safe_text(text, 40)
        ));
    };
    sketch_id(text, doc, registered)?;
    sections.iter().find(|s| s.id == id).copied().ok_or_else(|| {
        format!(
            "The plane of sketch {id} is not known to this server as a base plane or a plane \
             parallel to one (a sketch on an angled plane is not taken as a section), so it \
             cannot be checked against the path; draw the section again with se_sketch on such \
             a plane."
        )
    })
}

/// `se_sweep`'s checks: the ids, the section's loops and plane, and the path converted to
/// metres and checked as one open chain. `sections` holds the plane and loops of the
/// registered sketches.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_sweep(
    args: &SweepArgs,
    registered: &Registered,
    sections: &[SectionSketch],
) -> Result<SweepSpec, String> {
    let document = document_id(&args.document, registered)?;
    let section = section_sketch(&args.section, document, (registered, sections))?;
    let units = args.units.units();
    let elements = elements_in_metres(&args.path.elements, units);
    SweepSpec::new(document, section, PathInput { plane: args.path.plane, elements, units })
}

/// The path in words: its elements, its plane and its length in the caller's unit.
fn path_words(spec: &SweepSpec) -> String {
    let lines = spec.elements.iter().filter(|e| matches!(e, Element::Line { .. })).count();
    let arcs = spec.elements.len().saturating_sub(lines);
    format!(
        "a path of {lines} line(s) and {arcs} arc(s) on reference plane {}, {} long",
        spec.plane,
        in_units(spec.length, spec.units)
    )
}

/// The joints in words: how many are tied, and which are corners.
fn joint_words(spec: &SweepSpec) -> String {
    if spec.joints.is_empty() {
        return "The path is one element: it has no joints.".to_owned();
    }
    let corners = spec.corners();
    let tied = format!("{} joint(s) tied", spec.joints.len());
    if corners.is_empty() {
        return format!("{tied}, all tangent.");
    }
    let pair = |j: &Joint| {
        format!("elements {} and {}", j.first.saturating_add(1), j.second.saturating_add(1))
    };
    let pairs: Vec<String> = corners.iter().map(pair).collect();
    format!("{tied}; corner(s), not tangent, between {}. {MITRED}", pairs.join(", "))
}

/// The text of a dry run.
#[must_use]
pub fn sweep_dry_run(spec: &SweepSpec) -> String {
    dry_run_text(&format!(
        "{} (on reference plane {}) would be swept in {} along {}. {} {NOT_DRIVEN}",
        spec.section,
        spec.section_plane,
        spec.document,
        path_words(spec),
        joint_words(spec)
    ))
}

/// The lines about the path: what was swept along what, the joints, and the tangent
/// relations Solid Edge refused.
fn path_lines(out: &mut String, spec: &SweepSpec, done: &SweepDone) {
    let plane = done
        .plane_name
        .as_deref()
        .map(|n| format!(" (plane \"{}\")", safe_text(n, 100)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "Swept {} (on reference plane {}) along {}{plane}.",
        spec.section,
        spec.section_plane,
        path_words(spec)
    );
    let _ = writeln!(out, "{}", joint_words(spec));
    if !done.tangents_refused.is_empty() {
        let refused: Vec<String> =
            done.tangents_refused.iter().map(|why| safe_text(why, 300)).collect();
        let _ = writeln!(
            out,
            "Tangent relations refused (the ends are tied all the same): {}.",
            refused.join("; ")
        );
    }
}

/// The lines about the volume: before the sweep and what it gained. Whether the gain is
/// confirmed.
fn volume_lines(out: &mut String, done: &SweepDone) -> bool {
    if !done.had_body {
        out.push_str("The part had no body before: the sweep is its first feature.\n");
    } else if let Some(before) = done.volume_before {
        let note = done.before_accuracy.note();
        let _ = writeln!(out, "Body volume before the sweep: {}{note}.", volume_words(before));
    }
    match (done.gain(), done.added_material()) {
        (Some(gain), Some(true)) => {
            let note = done.accuracy().note();
            let _ = writeln!(out, "Volume gained: {}{note}.", volume_words(gain));
            true
        }
        (_, Some(false)) => {
            out.push_str("Volume gained: none; the body's volume did not go up.\n");
            false
        }
        _ => {
            out.push_str("Volume gained: unknown (a volume could not be read).\n");
            false
        }
    }
}

/// `se_sweep`'s text: the feature as the protrusions report it (its name, its status, the
/// body's volume and shells), then the path with its length and corners, the volume before
/// and the gain, and the note that the path is not driven. An error when the feature is not
/// OK, no new entry appeared, or the volume did not go up or could not be read.
///
/// # Errors
///
/// The text of an error result.
pub fn sweep_text(spec: &SweepSpec, done: &SweepDone) -> Result<String, String> {
    let feature = feature_text("Swept protrusion", spec.document, &done.feature);
    let (mut out, feature_ok) = match feature {
        Ok(text) => (text, true),
        Err(text) => (text, false),
    };
    path_lines(&mut out, spec, done);
    let gained = volume_lines(&mut out, done);
    if !(feature_ok && gained) {
        out.push_str(NOT_CONFIRMED);
        return Err(out);
    }
    let _ = writeln!(out, "{NOT_DRIVEN} Look at the part with se_view.");
    Ok(out)
}

#[cfg(test)]
mod tests;
