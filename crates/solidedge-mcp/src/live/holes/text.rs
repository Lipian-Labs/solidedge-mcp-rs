// SPDX-License-Identifier: MIT OR Apache-2.0
//! The texts of `se_hole`: the dry run, and the answer with each hole, the volume it removed
//! against the calculated volume, a tapped hole's thread as read back, and the body.
//!
//! A tapped hole is cut at its thread's minor diameter, read back from its hole data, so its
//! calculated volume is that of a plain hole of that diameter (`HoleShape::cut_at`). A modelled
//! thread removes more than that (an M6 thread through 20 mm measured 459.48 mm^3 against
//! 379.77 cosmetic), so the volume is then a least amount: only a removal below it is said.
//! The words for chamfers and the other options are in `options`, those for tolerances in
//! `tolerances`, those for a tapered hole in `taper`, and those for a pipe thread size in
//! `pipe`.

use std::fmt::Write as _;

use self::options::{cut_words, more_words, not_read_words, not_yet_words, option_words};
use self::pipe::pipe_words;
use self::taper::{other_end_words, taper_words};
use self::tolerances::tolerance_words;
use crate::backend::FeatureStatus;
use crate::backend::modeling::hole::thread::MAX_THREAD_TEXT;
use crate::backend::modeling::hole::{
    HoleDone, HoleExtent, HoleKind, HoleMade, HoleSpec, Located, Thread, ThreadRead, falls_short,
    in_units,
};
use crate::backend::modeling::plane::PlaneParent;
use crate::backend::modeling::{CUT_VOLUME_TOLERANCE, Point, Units};
use crate::live::modeling::{CUBIC_INCHES_PER_M3, dry_run_text};
use crate::live::safe_text;

/// Why a through-all hole has no calculated volume.
const NO_CALCULATED: &str = "A through-all hole is as long as the part is thick there, so no \
    volume is calculated to compare with.";
/// Why a through-next hole has no calculated volume.
const NO_CALCULATED_NEXT: &str = "A through-next hole is as long as the way to the next face of \
    the body, so no volume is calculated to compare with.";
/// Why a hole between two planes has no calculated volume.
const NO_CALCULATED_BETWEEN: &str = "A hole between two planes is as long as the distance between \
    them where it meets material, which is not read here, so no volume is calculated to compare \
    with.";
/// What a dry run of a tapped hole cannot check.
const SIZE_LATER: &str = "The size is checked when the hole is made: Solid Edge has no call \
    that lists the sizes of a hole database, and a dry run sends nothing.";
/// What a dry run of a modelled thread cannot check.
const MODELLED_LATER: &str = "Whether the thread can be modelled is known only when the hole \
    is made: the size needs a pitch in the hole database, and a hole whose thread is not \
    modelled is deleted again and refused.";
/// What a modelled thread removes beside the calculated cylinder.
const MODELLED_MORE: &str = "The modelled thread removes more than that, so only a removal \
    below it is reported.";

/// A volume in cubic metres and cubic inches.
pub(in crate::live) fn volume_words(cubic_metres: f64) -> String {
    format!("{cubic_metres:.6e} m^3 ({:.6} in^3)", cubic_metres * CUBIC_INCHES_PER_M3)
}

/// A standard, size or description in double quotes, made safe.
fn quoted(text: &str) -> String {
    format!("\"{}\"", safe_text(text, MAX_THREAD_TEXT))
}

/// A counterbore's, countersink's or counterdrill's sizes in words, after a comma, or the end
/// a tapered hole's diameter is at and its taper; empty for other kinds.
fn head_words(kind: &HoleKind, units: Units) -> String {
    let shown = |metres: f64| in_units(metres, units);
    match kind {
        HoleKind::Simple | HoleKind::Tapped(_) => String::new(),
        HoleKind::Tapered(taper) => taper_words(*taper),
        HoleKind::Counterbore { diameter, depth } => {
            format!(", counterbore {} wide and {} deep", shown(*diameter), shown(*depth))
        }
        HoleKind::Countersink { diameter, angle_deg } => {
            format!(", countersink {} wide at {angle_deg} degrees", shown(*diameter))
        }
        HoleKind::Counterdrill { diameter, depth, angle_deg } => format!(
            ", counterdrill {} wide and {} deep with a cone of {angle_deg} degrees",
            shown(*diameter),
            shown(*depth)
        ),
    }
}

/// How far the hole goes, in words.
fn extent_words(extent: HoleExtent, units: Units) -> String {
    match extent {
        HoleExtent::ThroughAll => "through all".to_owned(),
        HoleExtent::ThroughNext => "through to the next face".to_owned(),
        HoleExtent::FromTo { from, to } => format!("from {from} to {to}"),
        HoleExtent::Finite { depth, bottom_angle_deg: None } => {
            format!("{} deep with a flat bottom", in_units(depth, units))
        }
        HoleExtent::Finite { depth, bottom_angle_deg: Some(angle) } => {
            format!("{} deep to a V bottom of {angle} degrees", in_units(depth, units))
        }
    }
}

/// A tapped hole's thread as asked, in words.
fn thread_words(thread: &Thread, units: Units) -> String {
    format!(
        "of size {} from the hole database {}, {}-hand {} to {}",
        quoted(&thread.size),
        quoted(&thread.standard),
        thread.hand(),
        thread.noun(),
        thread.depth_words(units)
    )
}

/// The shape in words, in the caller's unit: kind, sizes, extent and options, and for a
/// tapered hole the diameter its other end comes to.
fn shape_words(spec: &HoleSpec) -> String {
    let shape = &spec.shape;
    let mut extent = format!("{}{}", extent_words(shape.extent, spec.units), option_words(spec));
    if let HoleKind::Tapered(taper) = shape.kind {
        extent.push_str(&other_end_words(shape, taper, spec.units));
    }
    if let HoleKind::Tapped(thread) = &shape.kind {
        return format!("tapped hole(s) {}, {extent}", thread_words(thread, spec.units));
    }
    format!(
        "{} hole(s) of diameter {}{}, {extent}",
        shape.kind.label(),
        in_units(shape.diameter, spec.units),
        head_words(&shape.kind, spec.units)
    )
}

/// `, into its right side`: the side of the plane the holes go into, after a comma; nothing
/// for holes between two planes, which take no side.
fn side_words(spec: &HoleSpec) -> String {
    match spec.shape.extent {
        HoleExtent::FromTo { .. } => String::new(),
        HoleExtent::Finite { .. } | HoleExtent::ThroughAll | HoleExtent::ThroughNext => {
            format!(", into its {} side", spec.side.label())
        }
    }
}

/// A centre in the caller's unit.
fn centre_words(centre: Point, units: Units) -> String {
    format!("({}, {})", in_units(centre.x, units), in_units(centre.y, units))
}

/// What a hole of the spec's shape removes from solid material without its chamfers, in cubic
/// metres; for a tapped hole, at the diameter it is cut at (the minor diameter unless another
/// was asked), as `made` read it back.
fn calculated(spec: &HoleSpec, made: Option<&HoleMade>) -> Option<f64> {
    if !matches!(spec.shape.kind, HoleKind::Tapped(_)) {
        return spec.options.volume(&spec.shape);
    }
    let cut = spec.options.cut_at(made?.thread.as_ref()?)?;
    spec.options.volume(&spec.shape.cut_at(cut))
}

/// Why a hole between two planes has no calculated volume, and for one with a head where the
/// head sits and where the hole ends.
fn between_words(spec: &HoleSpec, to: PlaneParent) -> String {
    if !spec.shape.kind.has_head() {
        return NO_CALCULATED_BETWEEN.to_owned();
    }
    format!(
        "The {} sits on reference plane {} (`plane`), where the hole starts, and the hole ends \
         on {to}. {NO_CALCULATED_BETWEEN}",
        spec.shape.kind.label(),
        spec.plane
    )
}

/// [`calculated`] as a sentence, or why there is none.
fn calculated_words(spec: &HoleSpec, made: Option<&HoleMade>) -> String {
    if let Some(volume) = calculated(spec, made) {
        let hole = if spec.shape.models_thread() {
            "a plain hole at the thread's minor diameter"
        } else {
            "a hole of this shape"
        };
        let more = more_words(spec).map(|more| format!(" {more}")).unwrap_or_default();
        return format!(
            "Calculated: {hole} removes {} from solid material.{more}",
            volume_words(volume)
        );
    }
    let cut = spec.options.cut();
    match (spec.shape.extent, made) {
        (HoleExtent::ThroughAll, _) => NO_CALCULATED.to_owned(),
        (HoleExtent::ThroughNext, _) => NO_CALCULATED_NEXT.to_owned(),
        (HoleExtent::FromTo { to, .. }, _) => between_words(spec, to),
        (HoleExtent::Finite { .. }, None) => not_yet_words(cut),
        (HoleExtent::Finite { .. }, Some(_)) => not_read_words(cut),
    }
}

/// The text of a dry run. A tapped hole's size is not checked: that needs Solid Edge.
#[must_use]
pub fn hole_dry_run(spec: &HoleSpec) -> String {
    let words = |centre: &Point| centre_words(*centre, spec.units);
    let centres: Vec<String> = spec.centres.iter().map(words).collect();
    let later = match &spec.shape.kind {
        HoleKind::Tapped(thread) if thread.physical => format!(" {SIZE_LATER} {MODELLED_LATER}"),
        HoleKind::Tapped(_) => format!(" {SIZE_LATER}"),
        _ => String::new(),
    };
    let tolerances = tolerance_words(spec, None).map(|t| format!(" {t}")).unwrap_or_default();
    dry_run_text(&format!(
        "{} would get {} {} on reference plane {}{}, at {}. {}{tolerances}{later}",
        spec.document,
        spec.centres.len(),
        shape_words(spec),
        spec.plane,
        side_words(spec),
        centres.join(", "),
        calculated_words(spec, None)
    ))
}

/// A diameter read back, in the caller's unit, or that it was not answered.
fn read_words(metres: Option<f64>, units: Units) -> String {
    metres.map_or_else(|| "not answered".to_owned(), |m| in_units(m, units))
}

/// The line of the thread a tapped hole's data read back: standard, size, the nominal, tap
/// drill and minor diameters, the diameter the hole is cut at or that the thread is modelled,
/// its depth and its hand, and for a pipe size its family and table data.
fn thread_line(spec: &HoleSpec, thread: &Thread, read: &ThreadRead) -> String {
    let units = spec.units;
    let minor = cut_words(&spec.options, read, units);
    let pipe = pipe_words(read, units);
    format!(
        "Thread read back: {} from the hole database {}, nominal diameter {}, tap drill \
         diameter {}, {minor}; thread depth {}; {}-hand{pipe}.\n",
        quoted(&read.description),
        quoted(&thread.standard),
        read_words(read.nominal, units),
        read_words(read.tap_drill, units),
        thread.depth_words(units),
        thread.hand()
    )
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
        let removed = self.removal(out, (index, made));
        status_ok && removed
    }

    /// The line of what hole `index` removed. Whether it removed material.
    fn removal(&self, out: &mut String, (index, made): (usize, &HoleMade)) -> bool {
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
        if let Some(calculated) = calculated(self.spec, Some(made))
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

/// The opening lines: what was placed, a tapped hole's thread as the first hole read it back,
/// the tolerances, and the calculated volume.
fn opening(spec: &HoleSpec, done: &HoleDone) -> String {
    let plane = done
        .plane_name
        .as_deref()
        .map(|n| format!(" (\"{}\")", safe_text(n, 100)))
        .unwrap_or_default();
    let first = done.holes.first();
    let mut out = format!(
        "Placed {} {} in {} on reference plane {}{plane}{}.\n",
        done.holes.len(),
        shape_words(spec),
        spec.document,
        spec.plane,
        side_words(spec)
    );
    if let (HoleKind::Tapped(thread), Some(read)) =
        (&spec.shape.kind, first.and_then(|h| h.thread.as_ref()))
    {
        out.push_str(&thread_line(spec, thread, read));
    }
    if let Some(tolerances) = tolerance_words(spec, first) {
        let _ = writeln!(out, "{tolerances}");
    }
    let _ = writeln!(out, "{}", calculated_words(spec, first));
    out
}

/// `se_hole`'s text: what was placed, then per hole its name, place, status, the variables of
/// its two dimensions and the volume it removed, then the body. An error when a hole's status
/// is not OK or its removal is not confirmed; the holes listed were added all the same.
///
/// # Errors
///
/// The text of an error result.
pub fn hole_text(spec: &HoleSpec, done: &HoleDone) -> Result<String, String> {
    let mut out = opening(spec, done);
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

mod options;
mod pipe;
mod taper;
mod tolerances;
