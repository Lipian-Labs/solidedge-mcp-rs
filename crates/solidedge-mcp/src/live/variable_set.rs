// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variable_set`'s arguments, checks and text (offered only in `full` mode), and the
//! `dimension_names` `se_sketch` takes. Everything here runs without Solid Edge: the server
//! calls [`prepare_variable_set`] first (a dry run stops after it) and renders the backend's
//! answer with [`set_text`]. The exposure and the comment are in `marks`, the limit in
//! `limits`.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::document_id_for;
use super::safe_text;
use crate::backend::constraints::{ConstraintPlan, ConstraintReport};
use crate::backend::formula::loop_text;
use crate::backend::modeling::{Needs, Registered, SketchSpec};
use crate::backend::variable_set::{
    Change, DimensionName, EntryState, LimitAsk, NameDone, NameKind, Named, Scan, SetAction,
    SetResult, UNITS_ANGLE, UNITS_DISTANCE, ValueUnits, VariableRefusal, VariableSetDone,
    VariableSetSpec, unplanned,
};
use crate::backend::variables::units_label;

mod limits;
mod marks;

/// Metres per inch.
const INCH_M: f64 = 0.0254;
/// Cubic inches per cubic metre.
const CUBIC_INCHES_PER_M3: f64 = 61_023.744_094_732_3;
/// The most characters of a formula shown.
pub(super) const SHOWN_FORMULA: usize = 300;
/// What is said for `units` with neither a formula, a value nor a limit's numbers.
const UNITS_ALONE: &str = "`units` goes with `formula` or `value`, or with `min`, `max` and \
                           `allowed`; leave it out to set only the exposure, the comment or \
                           `clear_limit`.";
/// What is said when nothing is asked.
const NOTHING_ASKED: &str = "Give `formula` (like \"Width/2\") or `value` with `units`; or, for \
                             a variable that exists, `expose`, `expose_name` or `comment`, a \
                             limit (`min`, `max`, `allowed`) or `clear_limit: true`.";

/// The unit of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ValueUnitsArg {
    /// Inches.
    In,
    /// Millimetres.
    Mm,
    /// Degrees.
    Deg,
    /// No unit.
    #[serde(rename = "none")]
    Scalar,
}

impl ValueUnitsArg {
    fn units(self) -> ValueUnits {
        match self {
            Self::In => ValueUnits::Inch,
            Self::Mm => ValueUnits::Millimetre,
            Self::Deg => ValueUnits::Degree,
            Self::Scalar => ValueUnits::Scalar,
        }
    }
}

/// Input of `se_variable_set`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct VariableSetArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The name: a letter, then letters, digits and underscores (at most 64), e.g. "Width". A
    /// new name is added; an existing variable or named dimension is changed.
    #[schemars(length(max = 64))]
    pub name: String,
    /// A formula, e.g. "Width/2", "2 in" or "IF(Width > 2 in, 1 in, 0.5 in)", using names of
    /// this document only. Give this or `value`; neither is needed when only `expose`,
    /// `expose_name`, `comment` or the limit of an existing entry is set.
    #[schemars(length(max = 256))]
    pub formula: Option<String>,
    /// A value in `units`. Give this or `formula`; an entry that has a formula takes no value,
    /// and a value outside the entry's limit is refused.
    pub value: Option<f64>,
    /// The unit of `value`: "in", "mm", "deg" or "none". With a `formula` it says what a new
    /// variable is: give "deg" for an angle and "none" for a count or a switch; without it a new
    /// variable is a distance. It is the unit of `min`, `max` and `allowed` too, which need it.
    pub units: Option<ValueUnitsArg>,
    /// true exposes the entry as a custom property of the file, under the exposed name it has
    /// or else its own name; false stops exposing it and keeps the exposed name.
    pub expose: Option<bool>,
    /// The name to expose the entry under, e.g. "Tube OD" (at most 64 characters); it exposes
    /// the entry too. A name another exposed entry has is refused before anything is sent.
    #[schemars(length(max = 64))]
    pub expose_name: Option<String>,
    /// The entry's comment (at most 256 characters, one line); "" clears it.
    #[schemars(length(max = 256))]
    pub comment: Option<String>,
    /// The lowest value the variable may take, in `units`: a range limit, with `max` or alone.
    /// Set after the value or formula; a range that does not hold the variable's value is
    /// refused. Variables only, not named dimensions.
    pub min: Option<f64>,
    /// The highest value the variable may take, in `units`, with `min` or alone; `min` must be
    /// below it.
    pub max: Option<f64>,
    /// true leaves `min` itself out (more than `min`); default false (at least `min`).
    pub min_exclusive: Option<bool>,
    /// true leaves `max` itself out (less than `max`); default false (at most `max`).
    pub max_exclusive: Option<bool>,
    /// The only values the variable may take, in `units`, e.g. [1, 2, 3] (at most 64): a list
    /// limit instead of a range. It must hold the variable's value.
    #[schemars(length(min = 1, max = 64))]
    pub allowed: Option<Vec<f64>>,
    /// true removes the variable's limit, a range or a list.
    pub clear_limit: Option<bool>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// What a dimension name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NameKindArg {
    /// The length of a line.
    Length,
    /// The diameter of a circle.
    Diameter,
    /// The radius of an arc.
    Radius,
}

/// A name (and formula) for one of `se_sketch`'s dimensions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
pub struct DimensionNameArg {
    /// The element, numbered from 1 in the order given.
    pub element: usize,
    /// "length" (of a line), "diameter" (of a circle) or "radius" (of an arc).
    pub kind: NameKindArg,
    /// The name, e.g. "TubeOD": a letter, then letters, digits and underscores.
    #[schemars(length(max = 64))]
    pub name: String,
    /// A formula for it, e.g. "Width" or "Width/2"; the size it gives is kept even when it
    /// differs from the one drawn.
    #[schemars(length(max = 256))]
    pub formula: Option<String>,
}

/// The `dimension_names` of `se_sketch` as plain data (checked against the sketch by
/// [`SketchSpec::with_names`]).
///
/// # Errors
///
/// The text of an error result.
pub fn dimension_names(args: Option<&[DimensionNameArg]>) -> Result<Vec<DimensionName>, String> {
    let mut out = Vec::new();
    for (at, a) in args.unwrap_or_default().iter().enumerate() {
        let Some(element) = a.element.checked_sub(1) else {
            let number = at.saturating_add(1);
            return Err(format!("dimension_names entry {number}: `element` counts from 1."));
        };
        let kind = match a.kind {
            NameKindArg::Length => NameKind::Length,
            NameKindArg::Diameter => NameKind::Diameter,
            NameKindArg::Radius => NameKind::Radius,
        };
        let name = a.name.trim().to_owned();
        out.push(DimensionName { element, kind, name, formula: a.formula.clone() });
    }
    Ok(out)
}

/// `se_variable_set`'s checks: the id, the exposure and comment, the limit, exactly one of
/// formula or value (or neither when an exposure, a comment or a limit is given), the name, the
/// formula or the value with its unit, and that a limit holds the value.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_variable_set(
    args: &VariableSetArgs,
    registered: &Registered,
) -> Result<VariableSetSpec, String> {
    let document = document_id_for(&args.document, registered, Needs::Model)?;
    let marks = marks::marks_of(args)?;
    let limit = limits::limit_of(args)?;
    let alone = !marks.is_empty() || limit.is_some();
    let units_alone = matches!(limit, Some(LimitAsk::Put { .. }));
    let change = change_of(args, (alone, units_alone))?;
    let spec = VariableSetSpec::new(document, &args.name, change)?.with_marks(marks);
    Ok(spec.with_limit(limit)?.with_units(args.units.map(ValueUnitsArg::units)))
}

/// The formula or value of the arguments; [`Change::Keep`] when neither is given and
/// something else is (`alone`), also with `units` when a limit needs them (`units_alone`).
fn change_of(
    args: &VariableSetArgs,
    (alone, units_alone): (bool, bool),
) -> Result<Change, String> {
    match (args.formula.as_deref(), args.value, args.units) {
        (Some(f), None, _) => Ok(Change::Formula(f.to_owned())),
        (None, Some(value), Some(units)) => Ok(Change::Value { value, units: units.units() }),
        (Some(_), Some(_), _) => Err("Give `formula` or `value`, not both.".to_owned()),
        (None, Some(_), None) => {
            Err("`value` needs `units`: \"in\", \"mm\", \"deg\" or \"none\".".to_owned())
        }
        (None, None, None) if alone => Ok(Change::Keep),
        (None, None, Some(_)) if units_alone => Ok(Change::Keep),
        (None, None, Some(_)) if alone => Err(UNITS_ALONE.to_owned()),
        (None, None, _) => Err(NOTHING_ASKED.to_owned()),
    }
}

/// What the change sets, in words.
fn change_words(change: &Change) -> String {
    match change {
        Change::Formula(f) => format!("the formula \"{}\"", safe_text(f.trim(), SHOWN_FORMULA)),
        Change::Value { value, units } => format!("the value {}", units.text(*value)),
        Change::Keep => "no new value or formula".to_owned(),
    }
}

/// The dry-run summary of a change.
#[must_use]
pub fn set_summary(spec: &VariableSetSpec) -> String {
    if matches!(spec.change, Change::Keep) {
        return format!("{}{}", marks::kept_summary(spec), limits::summary(spec));
    }
    format!(
        "{} in {} would get {}: added when the name is new, otherwise edited after a check for \
         loops between formulas.{}{}",
        spec.name,
        spec.document,
        change_words(&spec.change),
        marks::summary(&spec.marks),
        limits::summary(spec)
    )
}

/// `se_variable_set`'s text: an error when the change was refused, a feature failed, the
/// exposure, comment or limit did not come out as asked, or a limit held an entry back.
///
/// # Errors
///
/// The text of an error result.
pub fn set_text(spec: &VariableSetSpec, done: &VariableSetDone) -> Result<String, String> {
    let mut out = match &done.outcome {
        Err(refusal) => refusal_text(spec, done, refusal),
        Ok(result) => result_text(spec, done, result),
    };
    if !matches!(spec.change, Change::Keep) {
        out.push_str(&scan_note(&done.scan));
    }
    let fine = match &done.outcome {
        Ok(result) => {
            let marks_fine = marks::append(&mut out, (spec, &done.name), result);
            let limits_fine = limits::append(&mut out, (spec, &done.name), result);
            marks_fine && limits_fine && result.failed.is_empty()
        }
        Err(_) => false,
    };
    if fine { Ok(out) } else { Err(out) }
}

/// The line that says the loop check read only part of the variable table; empty when it
/// read all of it.
pub(super) fn scan_note(scan: &Scan) -> String {
    if !scan.partial() {
        return String::new();
    }
    let total = match scan.total {
        Some(t) => t.to_string(),
        None => "an unknown number".to_owned(),
    };
    let kinds = if scan.dimensions { "with dimensions" } else { "variables only" };
    format!(
        "The loop check was partial: it read {} of {total} entries ({kinds}); Solid Edge still \
         refuses a loop through the rest.\n",
        scan.read
    )
}

fn refusal_text(
    spec: &VariableSetSpec,
    done: &VariableSetDone,
    refusal: &VariableRefusal,
) -> String {
    let name = &done.name;
    let what = change_words(&spec.change);
    match refusal {
        VariableRefusal::Loop(path) => format!(
            "Refused: giving {name} {what} would close a loop: {}. Nothing was sent to Solid \
             Edge and nothing changed.\n",
            loop_text(path)
        ),
        VariableRefusal::HasFormula(formula) => format!(
            "Refused: {name} has the formula \"{}\", so Solid Edge would accept a value and \
             change nothing. Give `formula` to replace the formula, or change the names it \
             uses. Nothing changed.\n",
            safe_text(formula, SHOWN_FORMULA)
        ),
        VariableRefusal::Units(units) => format!(
            "Refused: the units type of {name} is {units} ({}); give it in {}. Nothing \
             changed.\n",
            units_label(*units).unwrap_or("unknown"),
            ValueUnits::wanted(*units)
        ),
        VariableRefusal::SolidEdge(code) => format!(
            "Solid Edge refused to {} {name} with {what}: {}. {}\n",
            if done.action == SetAction::Added { "add" } else { "edit" },
            code.words(name),
            if done.action == SetAction::Added {
                "Nothing was added."
            } else {
                "It keeps the old formula."
            }
        ),
        VariableRefusal::NotThere if spec.marks.is_empty() => limits::not_there_text(spec, name),
        VariableRefusal::NotThere => marks::not_there_text(spec, name),
        VariableRefusal::Exposure(block) => marks::blocked_text(block, name),
        VariableRefusal::Limit(block) => limits::refusal_text(block, (spec, name)),
    }
}

fn result_text(spec: &VariableSetSpec, done: &VariableSetDone, result: &SetResult) -> String {
    if matches!(spec.change, Change::Keep) {
        return marks::kept_text(spec, done, result);
    }
    let action = if done.action == SetAction::Added { "Added" } else { "Edited" };
    let mut out = format!(
        "{action} {} in {} with {}.\n",
        done.name,
        spec.document,
        change_words(&spec.change)
    );
    match &result.entry {
        Some(entry) => {
            let _ = writeln!(out, "Now: {}.", entry_line(entry));
        }
        None => out.push_str("It could not be read back.\n"),
    }
    if !result.dependents.is_empty() {
        let _ = writeln!(out, "Follows it directly ({}):", result.dependents.len());
        for d in &result.dependents {
            let _ = writeln!(out, "- {}", entry_line(d));
        }
    }
    if result.more_dependents > 0 {
        let _ = writeln!(out, "... and {} more not listed.", result.more_dependents);
    }
    let note = result.volume_accuracy.note();
    let volume = |v: f64| format!("{v:.6e} m^3 ({:.6} in^3){note}", v * CUBIC_INCHES_PER_M3);
    match (result.volume_before, result.volume_after) {
        (Some(b), Some(a)) => {
            let _ = writeln!(out, "Body volume: {} before, {} after.", volume(b), volume(a));
        }
        (None, Some(a)) => {
            let _ = writeln!(out, "Body volume after: {}.", volume(a));
        }
        (_, None) => out.push_str("No body volume to compare.\n"),
    }
    if !result.features_read {
        out.push_str(
            "The feature list could not be read whole, so a feature in trouble may be missing here.\n",
        );
    }
    if !result.failed.is_empty() {
        let _ = writeln!(out, "Failed features ({}):", result.failed.len());
        for f in &result.failed {
            let _ = writeln!(out, "- {}", safe_text(f, 100));
        }
    }
    out
}

/// One entry: name, value in its units, units type and formula.
pub(super) fn entry_line(e: &EntryState) -> String {
    let value = match (e.value, e.units) {
        (Some(v), Some(UNITS_DISTANCE)) => format!("{v:.9} m ({:.6} in)", v / INCH_M),
        (Some(v), Some(UNITS_ANGLE)) => format!("{v:.9} rad ({:.6} deg)", v.to_degrees()),
        (Some(v), _) => format!("{v}"),
        (None, _) => "value unknown".to_owned(),
    };
    let kind = e.units.and_then(units_label).map(|w| format!(", {w}")).unwrap_or_default();
    let formula = match e.formula.as_deref() {
        Some("") => ", no formula".to_owned(),
        Some(f) => format!(", formula \"{}\"", safe_text(f, SHOWN_FORMULA)),
        None => ", formula unknown".to_owned(),
    };
    format!("{} = {value}{kind}{formula}", safe_text(&e.name, 100))
}

/// A name and its formula: `TubeOD = Width`.
fn name_words(name: &str, formula: Option<&str>) -> String {
    match formula {
        Some(f) => format!("{name} = {}", safe_text(f.trim(), SHOWN_FORMULA)),
        None => name.to_owned(),
    }
}

/// The dry-run lines of a sketch's dimension names; empty when none were asked for.
#[must_use]
pub fn names_summary(spec: &SketchSpec, plan: &ConstraintPlan) -> String {
    if spec.names.is_empty() {
        return String::new();
    }
    let mut out = format!("\nDimension names ({}):", spec.names.len());
    for n in &spec.names {
        let _ = write!(out, "\n- {}: {}", n.label(), name_words(&n.name, n.formula.as_deref()));
        if let Some(why) = unplanned(spec, plan, n) {
            let _ = write!(out, " (will not be named: {why})");
        }
    }
    out
}

fn named_line(done: &NameDone, named: &Named) -> String {
    let mut line = format!("{}: {}", done.label, name_words(&done.name, done.formula.as_deref()));
    if let Some(why) = &named.formula_refused {
        let _ = write!(line, " (formula refused: {}; the name stays)", safe_text(why, 300));
    }
    if named.resized()
        && let (Some(drawn), Some(value)) = (named.drawn, named.value)
    {
        let _ = write!(
            line,
            ", drawn {drawn:.9} m, now {value:.9} m: the formula's size is kept ({:.6} in)",
            value / INCH_M
        );
    }
    line
}

/// The names a sketch gave its dimensions, and those it could not; empty when none were
/// asked for.
#[must_use]
pub fn names_text(report: &ConstraintReport) -> String {
    let mut named = Vec::new();
    let mut not_named = Vec::new();
    for done in &report.names {
        match &done.outcome {
            Ok(n) => named.push(named_line(done, n)),
            Err(why) => {
                let why = safe_text(why, 300);
                not_named.push(format!("{}: {} ({why})", done.label, done.name));
            }
        }
    }
    let mut out = String::new();
    for (heading, items) in [("Dimensions named", named), ("Dimensions not named", not_named)] {
        if items.is_empty() {
            continue;
        }
        let _ = write!(out, "\n{heading} ({}):", items.len());
        for item in items {
            let _ = write!(out, "\n- {item}");
        }
    }
    out
}

#[cfg(test)]
mod tests;
