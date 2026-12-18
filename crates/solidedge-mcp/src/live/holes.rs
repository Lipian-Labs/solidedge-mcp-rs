// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hole tool's arguments, checks and text: `se_hole` (offered only in `full` mode). It
//! follows the cutout tools of [`super::cutouts`]: the server calls [`prepare_hole`] first (a
//! dry run stops after it) and renders the backend's answer with [`hole_text`], which is an
//! error when a hole is not confirmed.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{CUBIC_INCHES_PER_M3, SideArg, UnitsArg, document_id, dry_run_text};
use super::safe_text;
use crate::backend::FeatureStatus;
use crate::backend::modeling::hole::{
    COUNTERSINK_ANGLE_DEFAULT_DEG, HoleDone, HoleExtent, HoleKind, HoleShape, HoleSpec, Located,
    check_count, falls_short, in_units,
};
use crate::backend::modeling::{CUT_VOLUME_TOLERANCE, Point, Registered, Side, Units, length};

/// Refusals of `se_hole`'s extent.
const BOTH_EXTENTS: &str = "Give `depth` or `through_all: true`, not both.";
/// See [`BOTH_EXTENTS`].
const NO_EXTENT: &str = "Give the hole's depth as `depth`, or `through_all: true`.";
/// See [`BOTH_EXTENTS`].
const BOTTOM_NEEDS_DEPTH: &str = "`bottom_angle` is for a hole with a `depth`; a through-all \
    hole has no bottom. Leave it out, or give `depth` instead of `through_all`.";
/// Why a tapped hole is refused.
const NO_TAPPED: &str = "Tapped holes are not offered yet: they need the thread tables of the \
    installed hole database. Give `kind` \"simple\", \"counterbore\" or \"countersink\"; a \
    simple hole of the tap drill's diameter can stand in for now.";
/// The words that ask for a tapped hole.
const TAPPED_WORDS: [&str; 4] = ["tapped", "threaded", "thread", "tap"];
/// Why a through-all hole has no calculated volume.
const NO_CALCULATED: &str = "A through-all hole is as long as the part is thick there, so no \
    volume is calculated to compare with.";
/// What a counterbore lacks.
const NO_COUNTERBORE: &str = "A counterbore needs `counterbore_diameter` and `counterbore_depth`.";
/// What a countersink lacks.
const NO_COUNTERSINK: &str = "A countersink needs `countersink_diameter`.";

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
    /// "simple" (default), "counterbore" or "countersink". Tapped holes are not offered yet.
    #[schemars(length(max = 32))]
    pub kind: Option<String>,
    /// The hole's diameter, above zero.
    pub diameter: f64,
    /// For a counterbore: its diameter, larger than `diameter`.
    pub counterbore_diameter: Option<f64>,
    /// For a counterbore: its depth; a finite hole's `depth` includes it.
    pub counterbore_depth: Option<f64>,
    /// For a countersink: its diameter at the surface, larger than `diameter`.
    pub countersink_diameter: Option<f64>,
    /// For a countersink: its full angle in degrees, 60 to 120 (default 82).
    pub countersink_angle: Option<f64>,
    /// The hole's depth from the plane, above zero; give this or `through_all`.
    pub depth: Option<f64>,
    /// true: through the whole body.
    pub through_all: Option<bool>,
    /// For a hole with a `depth`: the full angle of a V bottom in degrees, above 0 and below
    /// 180 (118 is a common drill point); the depth is then measured to where the cone
    /// starts. 0 or left out: a flat bottom.
    pub bottom_angle: Option<f64>,
    /// "right" (default) or "left": the side of the plane the holes go into, named as for
    /// se_extrude. A side that points away from the material removes nothing.
    pub side: Option<SideArg>,
    /// Check only; send nothing.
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

/// Refuse the sizes of another kind that were given for a `kind` hole.
fn refuse_foreign(kind: &str, foreign: &[HeadSize]) -> Result<(), String> {
    let extra: Vec<&str> = foreign.iter().filter(|size| size.1).map(|size| size.0).collect();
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
    refuse_foreign("counterbore", &countersink_sizes(args))?;
    let (Some(diameter), Some(depth)) = (args.counterbore_diameter, args.counterbore_depth) else {
        return Err(NO_COUNTERBORE.to_owned());
    };
    let diameter = length(diameter, units, "counterbore_diameter")?;
    let depth = length(depth, units, "counterbore_depth")?;
    Ok(HoleKind::Counterbore { diameter, depth })
}

/// A countersink's diameter in metres and its angle, 82 degrees when not given.
fn countersink_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    refuse_foreign("countersink", &counterbore_sizes(args))?;
    let Some(diameter) = args.countersink_diameter else {
        return Err(NO_COUNTERSINK.to_owned());
    };
    let diameter = length(diameter, units, "countersink_diameter")?;
    let angle_deg = args.countersink_angle.unwrap_or(COUNTERSINK_ANGLE_DEFAULT_DEG);
    Ok(HoleKind::Countersink { diameter, angle_deg })
}

/// The kind of hole `args` ask for, with its sizes in metres.
fn hole_kind(args: &HoleArgs, units: Units) -> Result<HoleKind, String> {
    let word = args.kind.as_deref().unwrap_or("simple").trim().to_lowercase();
    match word.as_str() {
        "simple" => {
            refuse_foreign("simple", &[counterbore_sizes(args), countersink_sizes(args)].concat())?;
            Ok(HoleKind::Simple)
        }
        "counterbore" => counterbore_kind(args, units),
        "countersink" => countersink_kind(args, units),
        tapped if TAPPED_WORDS.contains(&tapped) => Err(NO_TAPPED.to_owned()),
        other => Err(format!(
            "`kind` is \"{}\"; give \"simple\", \"counterbore\" or \"countersink\".",
            safe_text(other, 40)
        )),
    }
}

/// How far the hole goes: exactly one of `depth` and `through_all`.
fn hole_extent(args: &HoleArgs, units: Units) -> Result<HoleExtent, String> {
    // A bottom angle of zero is a flat bottom, as when it is left out.
    let bottom_angle_deg = args.bottom_angle.filter(|angle| *angle != 0.0);
    match (args.depth, args.through_all == Some(true)) {
        (Some(_), true) => Err(BOTH_EXTENTS.to_owned()),
        (None, false) => Err(NO_EXTENT.to_owned()),
        (None, true) if bottom_angle_deg.is_some() => Err(BOTTOM_NEEDS_DEPTH.to_owned()),
        (None, true) => Ok(HoleExtent::ThroughAll),
        (Some(depth), false) => {
            let depth = length(depth, units, "depth")?;
            Ok(HoleExtent::Finite { depth, bottom_angle_deg })
        }
    }
}

/// `se_hole`'s checks: the id, the kind with its own sizes, exactly one extent, and the
/// centres and sizes converted to metres and checked against each other.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_hole(args: &HoleArgs, registered: &Registered) -> Result<HoleSpec, String> {
    let document = document_id(&args.document, registered)?;
    check_count(args.at.len())?;
    let units = args.units.units();
    let diameter = length(args.diameter, units, "diameter")?;
    let kind = hole_kind(args, units)?;
    let extent = hole_extent(args, units)?;
    let metres = units.metres();
    let centres = args.at.iter().map(|c| Point { x: c.x * metres, y: c.y * metres }).collect();
    let side = args.side.map_or(Side::Right, SideArg::side);
    let shape = HoleShape { diameter, kind, extent };
    HoleSpec { document, plane: args.plane, side, centres, shape, units }.checked()
}

/// A volume in cubic metres and cubic inches.
pub(super) fn volume_words(cubic_metres: f64) -> String {
    format!("{cubic_metres:.6e} m^3 ({:.6} in^3)", cubic_metres * CUBIC_INCHES_PER_M3)
}

/// The shape in words, in the caller's unit: kind, sizes and extent.
fn shape_words(spec: &HoleSpec) -> String {
    let shown = |metres: f64| in_units(metres, spec.units);
    let shape = &spec.shape;
    let head = match shape.kind {
        HoleKind::Simple => String::new(),
        HoleKind::Counterbore { diameter, depth } => {
            format!(", counterbore {} wide and {} deep", shown(diameter), shown(depth))
        }
        HoleKind::Countersink { diameter, angle_deg } => {
            format!(", countersink {} wide at {angle_deg} degrees", shown(diameter))
        }
    };
    let extent = match shape.extent {
        HoleExtent::ThroughAll => "through all".to_owned(),
        HoleExtent::Finite { depth, bottom_angle_deg: None } => {
            format!("{} deep with a flat bottom", shown(depth))
        }
        HoleExtent::Finite { depth, bottom_angle_deg: Some(angle) } => {
            format!("{} deep to a V bottom of {angle} degrees", shown(depth))
        }
    };
    format!("{} hole(s) of diameter {}{head}, {extent}", shape.kind.label(), shown(shape.diameter))
}

/// A centre in the caller's unit.
fn centre_words(centre: Point, units: Units) -> String {
    format!("({}, {})", in_units(centre.x, units), in_units(centre.y, units))
}

/// What a hole of the spec's shape removes from solid material, as a sentence.
fn calculated_words(spec: &HoleSpec) -> String {
    match spec.shape.volume() {
        Some(volume) => format!(
            "Calculated: a hole of this shape removes {} from solid material.",
            volume_words(volume)
        ),
        None => NO_CALCULATED.to_owned(),
    }
}

/// The text of a dry run.
#[must_use]
pub fn hole_dry_run(spec: &HoleSpec) -> String {
    let words = |centre: &Point| centre_words(*centre, spec.units);
    let centres: Vec<String> = spec.centres.iter().map(words).collect();
    dry_run_text(&format!(
        "{} would get {} {} on reference plane {}, into its {} side, at {}. {}",
        spec.document,
        spec.centres.len(),
        shape_words(spec),
        spec.plane,
        spec.side.label(),
        centres.join(", "),
        calculated_words(spec)
    ))
}

/// How one coordinate is held, in words. `axis` is the coordinate and `base` the base axis
/// it is measured from.
fn located_words((axis, base): (&str, &str), located: &Located) -> String {
    match located {
        Located::Driven { variable, value } => {
            let name = variable.as_deref().map_or_else(
                || "a dimension whose name could not be read".to_owned(),
                |v| format!("\"{}\"", safe_text(v, 100)),
            );
            let value = value.map(|v| format!(" = {v:.9} m")).unwrap_or_default();
            format!("{axis} is driven by {name}{value}")
        }
        Located::OnAxis => format!(
            "{axis} is not driven: the centre lies on the base {base} axis, where a distance \
             of zero cannot be dimensioned"
        ),
        Located::NotDriven(why) => format!("{axis} is not driven: {}", safe_text(why, 300)),
    }
}

/// What `se_hole` did, with what was asked.
struct Report<'a> {
    /// What was asked.
    spec: &'a HoleSpec,
    /// What the backend answered.
    done: &'a HoleDone,
}

impl Report<'_> {
    /// Hole `index`'s lines: name, place, status, dimensions and volume removed. Whether it
    /// is confirmed: status OK and material removed.
    fn hole(&self, out: &mut String, index: usize) -> bool {
        let Some(made) = self.done.holes.get(index) else {
            return true;
        };
        let name = made
            .name
            .as_deref()
            .map_or_else(|| "(no name)".to_owned(), |n| format!("\"{}\"", safe_text(n, 100)));
        let (status, status_ok) = match made.status {
            Some(FeatureStatus::Ok) => ("OK".to_owned(), true),
            Some(other) => (format!("{other:?}").to_lowercase(), false),
            None => ("unknown".to_owned(), false),
        };
        let place = centre_words(made.centre, self.spec.units);
        let depth = made
            .depth
            .map(|d| format!(", depth {}", in_units(d, self.spec.units)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{}. {name} at {place}, status {status}{depth}: {}; {}.",
            index.saturating_add(1),
            located_words(("x", "y"), &made.x),
            located_words(("y", "x"), &made.y)
        );
        let removed = self.removal(out, index);
        status_ok && removed
    }

    /// The line of what hole `index` removed. Whether it removed material.
    fn removal(&self, out: &mut String, index: usize) -> bool {
        let ahead = self.done.volume_ahead_of(index);
        let (Some(removed), Some(ahead)) = (self.done.removed_by(index), ahead) else {
            out.push_str("   Volume removed: unknown (a volume could not be read).\n");
            return false;
        };
        if removed <= ahead.abs() * CUT_VOLUME_TOLERANCE {
            out.push_str(
                "   Volume removed: none; the body's volume did not go down. The hole stays in \
                 the feature list (nothing was deleted).\n",
            );
            return false;
        }
        let note = self.done.volume_accuracy.note();
        let _ = writeln!(out, "   Volume removed: {}{note}.", volume_words(removed));
        if let Some(calculated) = self.spec.shape.volume()
            && falls_short(removed, calculated)
        {
            out.push_str(
                "   That is less than the calculated volume: the hole only partly met material \
                 (it ran out of the part, or crossed an opening).\n",
            );
        }
        true
    }

    /// The lines about the whole body: its volume before and after, and its shells.
    fn body(&self, out: &mut String) {
        let note = self.done.volume_accuracy.note();
        let volumes = [("before", self.done.volume_before), ("after", self.done.volume())];
        for (label, volume) in volumes {
            if let Some(v) = volume {
                let _ = writeln!(out, "Body volume {label}: {}{note}.", volume_words(v));
            }
        }
        if let Some(removed) = self.done.removed() {
            let _ = writeln!(out, "Volume removed in all: {}{note}.", volume_words(removed));
        }
        if let Some(n) = self.done.shells {
            let _ = writeln!(
                out,
                "Body shells: {n}{}.",
                if n == 1 { " (one connected solid)" } else { " (not one connected solid)" }
            );
        }
    }
}

/// `se_hole`'s text: what was placed, then per hole its name, place, status, the variables of
/// its two dimensions and the volume it removed, then the body. An error when a hole's status
/// is not OK or its removal is not confirmed; the holes listed were added all the same.
///
/// # Errors
///
/// The text of an error result.
pub fn hole_text(spec: &HoleSpec, done: &HoleDone) -> Result<String, String> {
    let plane = done
        .plane_name
        .as_deref()
        .map(|n| format!(" (\"{}\")", safe_text(n, 100)))
        .unwrap_or_default();
    let mut out = format!(
        "Placed {} {} in {} on reference plane {}{plane}, into its {} side.\n{}\n",
        done.holes.len(),
        shape_words(spec),
        spec.document,
        spec.plane,
        spec.side.label(),
        calculated_words(spec)
    );
    let report = Report { spec, done };
    let mut ok = done.holes.len() == spec.centres.len();
    for index in 0..done.holes.len() {
        ok &= report.hole(&mut out, index);
    }
    report.body(&mut out);
    if !ok {
        out.push_str(
            "Not every hole is confirmed (see above). The holes listed were added and stay; \
             check them with se_features and se_view before placing any again.\n",
        );
        return Err(out);
    }
    out.push_str(
        "Move a hole by setting the variable of one of its dimensions with se_variable_set. \
         Look at the part with se_view.\n",
    );
    Ok(out)
}

#[cfg(test)]
mod tests;
