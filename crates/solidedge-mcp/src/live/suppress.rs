// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_feature_suppress`'s arguments, checks and text (offered only in `full` mode).
//! Everything here runs without Solid Edge: the server calls [`prepare_suppress`] first (a dry
//! run stops after it) and renders the backend's answer with [`suppress_text`].

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{CUBIC_INCHES_PER_M3, document_id};
use super::safe_text;
use super::variable_set::{SHOWN_FORMULA, entry_line, scan_note};
use crate::backend::features::FeatureStatus;
use crate::backend::formula::{FormulaRefusal, loop_text};
use crate::backend::modeling::Registered;
use crate::backend::modeling::suppress::{
    FeatureState, SuppressChange, SuppressDone, SuppressRefusal, SuppressResult, SuppressSpec,
};

/// The most characters of a feature's or a variable's name shown.
const SHOWN_NAME: usize = 100;

/// Input of `se_feature_suppress`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FeatureSuppressArgs {
    /// The document id se_part_new returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The feature's name as se_features and the feature tools print it, e.g. "Hole_1" or
    /// "ExtrudedCutout_2"; compared whole, ignoring case.
    #[schemars(length(max = 128))]
    pub feature: String,
    /// Suppress the feature (true) or bring it back (false) by hand. Give this or `formula`; a
    /// feature whose suppress variable has a formula takes no state by hand.
    pub suppressed: Option<bool>,
    /// A formula for the feature's suppress variable, using names of this document only: the
    /// feature is suppressed when it gives 1 and present when it gives 0, e.g. "NoHole" or
    /// "IF(Width < 0.025, 1, 0)" (lengths inside a formula are plain numbers in metres). An
    /// empty text removes the formula and keeps the present state. Give this or `suppressed`.
    #[schemars(length(max = 256))]
    pub formula: Option<String>,
    /// A new name for the feature's suppress variable (it starts as the feature's name with
    /// "_Suppress"): a letter, then letters, digits and underscores, at most 64.
    #[schemars(length(max = 64))]
    pub name: Option<String>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// The most characters any text argument may have as it arrives, before it is trimmed: the
/// longest limit among them. Each argument's own, smaller limit is checked after trimming.
const MAX_RAW_CHARS: usize = 256;

/// `se_feature_suppress`'s checks: the id, the feature's name, exactly one of a state or a
/// formula, and the new name.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_suppress(
    args: &FeatureSuppressArgs,
    registered: &Registered,
) -> Result<SuppressSpec, String> {
    let texts = [
        ("document", Some(args.document.as_str())),
        ("feature", Some(args.feature.as_str())),
        ("formula", args.formula.as_deref()),
        ("name", args.name.as_deref()),
    ];
    for (label, text) in texts {
        if text.is_some_and(|t| t.chars().count() > MAX_RAW_CHARS) {
            return Err(format!(
                "`{label}` is longer than {MAX_RAW_CHARS} characters; nothing was sent."
            ));
        }
    }
    let document = document_id(&args.document, registered)?;
    let change = match (args.suppressed, args.formula.as_deref()) {
        (Some(suppressed), None) => SuppressChange::State(suppressed),
        (None, Some(formula)) => SuppressChange::formula(formula),
        (Some(_), Some(_)) => return Err("Give `suppressed` or `formula`, not both.".to_owned()),
        (None, None) => {
            let text = "Give `suppressed` (true or false), or `formula` (like \"NoHole\" or \
                        \"IF(Width < 0.025, 1, 0)\"; \"\" removes the formula).";
            return Err(text.to_owned());
        }
    };
    SuppressSpec::new(document, &args.feature, change)?.renamed(args.name.as_deref())
}

/// A formula in double quotes, made safe.
fn quoted(formula: &str) -> String {
    format!("\"{}\"", safe_text(formula, SHOWN_FORMULA))
}

/// The dry-run summary of a change.
#[must_use]
pub fn suppress_summary(spec: &SuppressSpec) -> String {
    let feature = safe_text(&spec.feature, SHOWN_NAME);
    let document = spec.document;
    let mut out = match &spec.change {
        SuppressChange::State(true) => format!(
            "{feature} in {document} would be suppressed by hand through its suppress variable \
             (refused when that variable has a formula)."
        ),
        SuppressChange::State(false) => format!(
            "{feature} in {document} would be brought back by hand through its suppress \
             variable (refused when that variable has a formula)."
        ),
        SuppressChange::Formula(f) => format!(
            "The suppress variable of {feature} in {document} would get the formula {} after a \
             check for loops between formulas: the feature is suppressed when it gives 1 and \
             present when it gives 0.",
            quoted(f)
        ),
        SuppressChange::ClearFormula => format!(
            "The suppress variable of {feature} in {document} would lose its formula; the \
             feature's present state would stay."
        ),
    };
    if let Some(name) = &spec.rename {
        let _ = write!(out, " The suppress variable would be renamed to {name}.");
    }
    out
}

/// `se_feature_suppress`'s text: an error when the change was refused, the new name was
/// refused, or a feature is now in trouble.
///
/// # Errors
///
/// The text of an error result.
pub fn suppress_text(spec: &SuppressSpec, done: &SuppressDone) -> Result<String, String> {
    let mut out = match &done.outcome {
        Err(refusal) => refusal_text(spec, done, refusal),
        Ok(result) => result_text(spec, done, result),
    };
    out.push_str(&scan_note(&done.scan));
    let fine =
        matches!(&done.outcome, Ok(r) if r.troubled.is_empty() && r.rename_refused.is_none());
    if fine { Ok(out) } else { Err(out) }
}

/// The formula a request gives, in quotes; "the formula" for a request that gives none.
fn asked_formula(spec: &SuppressSpec) -> String {
    match &spec.change {
        SuppressChange::Formula(f) => quoted(f),
        SuppressChange::State(_) | SuppressChange::ClearFormula => "the formula".to_owned(),
    }
}

fn refusal_text(spec: &SuppressSpec, done: &SuppressDone, refusal: &SuppressRefusal) -> String {
    let feature = safe_text(&done.feature, SHOWN_NAME);
    let variable = safe_text(&done.variable, SHOWN_NAME);
    let unchanged = "The feature and its suppress variable are as they were.";
    match refusal {
        SuppressRefusal::HasFormula(formula) => format!(
            "Refused: the suppress variable of {feature} ({variable}) has the formula {}. Solid \
             Edge would take a state set by hand and silently remove that formula. Change the \
             variables the formula uses with se_variable_set, or give `formula: \"\"` first to \
             remove the formula (the state stays). {unchanged}\n",
            quoted(formula)
        ),
        SuppressRefusal::Loop(path) => format!(
            "Refused: giving {variable} the formula {} would close a loop: {}. Nothing was put. \
             {unchanged}\n",
            asked_formula(spec),
            loop_text(path)
        ),
        SuppressRefusal::NameTaken(taken) => format!(
            "Refused: the name {} is already used by another variable or dimension of {}; give \
             another `name`. Nothing was put. {unchanged}\n",
            safe_text(taken, SHOWN_NAME),
            spec.document
        ),
        SuppressRefusal::NameUnchecked(name) => format!(
            "Refused: the variable table of {} was read only in part, so whether the name {} \
             is free is unknown. Leave `name` out, or rename the variable in Solid Edge. Nothing \
             was put. {unchanged}\n",
            spec.document,
            safe_text(name, SHOWN_NAME)
        ),
        SuppressRefusal::SolidEdge(code) => {
            let mut out = format!(
                "Solid Edge refused {} for {variable}: {}. It keeps the old formula.\n",
                asked_formula(spec),
                code.words(&variable)
            );
            if *code == FormulaRefusal::UnknownName {
                out.push_str(
                    "A unit inside a formula is refused with the same code: lengths inside a \
                     formula are plain numbers in metres, so write IF(Width < 0.025, 1, 0), not \
                     IF(Width < 25 mm, 1, 0).\n",
                );
            }
            out
        }
    }
}

/// What was done, as the first line.
fn done_line(spec: &SuppressSpec, done: &SuppressDone) -> String {
    let feature = safe_text(&done.feature, SHOWN_NAME);
    let document = spec.document;
    match &spec.change {
        SuppressChange::State(true) => format!("Suppressed {feature} in {document} by hand.\n"),
        SuppressChange::State(false) => format!("Brought back {feature} in {document} by hand.\n"),
        SuppressChange::Formula(f) => format!(
            "Gave the suppress variable of {feature} in {document} the formula {}: the feature \
             is suppressed when it gives 1 and present when it gives 0.\n",
            quoted(f)
        ),
        SuppressChange::ClearFormula => format!(
            "Removed the formula from the suppress variable of {feature} in {document}; the \
             feature's state stays.\n"
        ),
    }
}

/// A status in words, as `se_features` flags it.
fn status_words(status: FeatureStatus) -> String {
    match status {
        FeatureStatus::Ok => "OK".to_owned(),
        FeatureStatus::Failed => "failed".to_owned(),
        FeatureStatus::Warned => "warning".to_owned(),
        FeatureStatus::Suppressed => "suppressed".to_owned(),
        FeatureStatus::RolledBack => "rolled back".to_owned(),
        FeatureStatus::Other(n) => format!("status {n}"),
    }
}

/// A feature's state in words: `present, status OK`.
fn state_words(state: &FeatureState) -> String {
    let mut out = match state.is_suppressed() {
        Some(true) => "suppressed".to_owned(),
        Some(false) => "present".to_owned(),
        None => "state unknown".to_owned(),
    };
    if let Some(status) = state.status {
        let _ = write!(out, ", status {}", status_words(status));
    }
    out
}

fn result_text(spec: &SuppressSpec, done: &SuppressDone, result: &SuppressResult) -> String {
    let mut out = done_line(spec, done);
    let _ = writeln!(
        out,
        "Feature before: {}. Now: {}.",
        state_words(&done.before),
        state_words(&result.after)
    );
    match &result.variable {
        Some(entry) => {
            let _ = writeln!(out, "Suppress variable: {}.", entry_line(entry));
        }
        None => out.push_str("The suppress variable could not be read back.\n"),
    }
    out.push_str(&rename_line(spec, done, result));
    uses_lines(&mut out, result);
    volume_line(&mut out, result);
    if !result.features_read {
        out.push_str(
            "The feature list could not be read whole, so a feature in trouble may be missing here.\n",
        );
    }
    if !result.troubled.is_empty() {
        let _ = writeln!(out, "Features now in trouble ({}):", result.troubled.len());
        for t in &result.troubled {
            let name = safe_text(&t.name, SHOWN_NAME);
            let _ = writeln!(out, "- {name}: {}", status_words(t.status));
        }
        out.push_str(
            "A feature that builds on a suppressed one cannot be computed; bring the \
             suppressed feature back, or suppress these too.\n",
        );
    }
    out
}

/// What became of the new name, as a line; empty when none was asked for.
fn rename_line(spec: &SuppressSpec, done: &SuppressDone, result: &SuppressResult) -> String {
    let Some(new) = &spec.rename else { return String::new() };
    let old = safe_text(&done.variable, SHOWN_NAME);
    match &result.rename_refused {
        Some(why) => format!(
            "The new name was refused: {}. The variable keeps the name {old}; the change above \
             was made.\n",
            safe_text(why, SHOWN_FORMULA)
        ),
        None if *new == done.variable => {
            format!("The suppress variable already had the name {old}.\n")
        }
        None => format!("The suppress variable was renamed from {old} to {new}.\n"),
    }
}

/// The entries the suppress variable's formula uses, and what changing them does.
fn uses_lines(out: &mut String, result: &SuppressResult) {
    let formula = result.variable.as_ref().and_then(|v| v.formula.as_deref()).unwrap_or_default();
    if formula.trim().is_empty() {
        return;
    }
    if !result.uses.is_empty() {
        let _ = writeln!(out, "Its formula uses ({}):", result.uses.len());
        for used in &result.uses {
            let _ = writeln!(out, "- {}", entry_line(used));
        }
    }
    if result.more_uses > 0 {
        let _ = writeln!(out, "... and {} more not listed.", result.more_uses);
    }
    out.push_str(
        "se_variable_set on the variables the formula uses now switches the feature; se_drives \
         shows the chain.\n",
    );
}

/// The body's volume before and after, or that there is no body.
fn volume_line(out: &mut String, result: &SuppressResult) {
    let note = result.volume_accuracy.note();
    let volume = |v: Option<f64>| match v {
        Some(v) => format!("{v:.6e} m^3 ({:.6} in^3){note}", v * CUBIC_INCHES_PER_M3),
        None => "none read".to_owned(),
    };
    let before = volume(result.volume_before);
    let after = volume(result.volume_after);
    let _ = writeln!(out, "Body volume: {before} before, {after} after.");
    if result.volume_after.is_none() {
        out.push_str(
            "No body volume was read. With the base feature suppressed there is no body, \
             because everything built on it is suppressed too; se_features shows the states.\n",
        );
    }
}

#[cfg(test)]
mod tests;
