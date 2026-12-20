// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit `se_variable_set` sets: its checked arguments, the dry-run words, the refusals,
//! and the lines of the answer, each written from what Solid Edge held when it was read back:
//! the limit, a value Solid Edge did not take, and the entries their limit held back.

use std::fmt::Write as _;

use super::{SHOWN_FORMULA, ValueUnitsArg, VariableSetArgs};
use crate::backend::constraints::VALUE_TOLERANCE;
use crate::backend::variable_set::limits::{
    Limit, LimitGiven, database, ignored_words, list_words, shown, shown_units,
};
use crate::backend::variable_set::{
    Change, HeldBack, LimitAsk, LimitBlock, LimitDone, LimitPut, LimitState, SetResult, ValueUnits,
    VariableSetSpec,
};
use crate::live::safe_text;

/// What is said after a refusal found before anything was sent.
const NOTHING_SENT: &str = "Nothing was sent to Solid Edge and nothing changed.";
/// What is said when the entry was not found again for its limit.
const NOT_FOUND: &str = "The entry could not be found again after the change; no limit was put.";
/// The most characters of an entry's name shown.
const SHOWN_NAME: usize = 100;

/// The checked limit of the arguments; its numbers are in `units`.
///
/// # Errors
///
/// The text of an error result.
pub(super) fn limit_of(args: &VariableSetArgs) -> Result<Option<LimitAsk>, String> {
    let given = LimitGiven {
        min: args.min,
        max: args.max,
        min_exclusive: args.min_exclusive,
        max_exclusive: args.max_exclusive,
        allowed: args.allowed.clone(),
        clear: args.clear_limit == Some(true),
    };
    LimitAsk::new(&given, args.units.map(ValueUnitsArg::units))
}

/// The dry-run sentences of the limit; empty when none is asked and no value is set.
pub(super) fn summary(spec: &VariableSetSpec) -> String {
    let mut out = String::new();
    if matches!(spec.change, Change::Value { .. }) {
        out.push_str(" A value outside the present limit of the entry is refused first.");
    }
    match &spec.limit {
        Some(LimitAsk::Put { limit, units }) => {
            let _ = write!(
                out,
                " Then {} would be set as its limit (a variable only, not a named dimension), \
                 and refused when it does not hold the value.",
                limit.words(*units)
            );
        }
        Some(LimitAsk::Clear) => out.push_str(" Its limit, a range or a list, would be removed."),
        None => {}
    }
    out
}

/// What is said when the name is not in the table and only a limit was asked.
pub(super) fn not_there_text(spec: &VariableSetSpec, name: &str) -> String {
    format!(
        "Refused: {} has no variable {name}, and a limit is for one that exists. Give `formula` \
         or `value` with `units` to add it with the limit. Nothing changed.\n",
        spec.document
    )
}

/// The limit asked and the unit of its numbers, when one is put.
fn asked(spec: &VariableSetSpec) -> Option<(&Limit, ValueUnits)> {
    match &spec.limit {
        Some(LimitAsk::Put { limit, units }) => Some((limit, *units)),
        Some(LimitAsk::Clear) | None => None,
    }
}

/// Why `block` stopped the value or the limit of the entry `name`, in words.
fn block_words(block: &LimitBlock, (spec, name): (&VariableSetSpec, &str)) -> String {
    let units = shown_units(spec.units, None);
    match block {
        LimitBlock::Outside { value, limit } => format!(
            "{} is outside the limit of {name}, {}, and Solid Edge would keep the old value with \
             no error. Give a value inside it, a new limit with the value (`min`, `max`, \
             `allowed`), or `clear_limit: true` to remove the limit.",
            shown(units, *value),
            limit.words(units)
        ),
        LimitBlock::WouldNotHold { value } => match asked(spec) {
            Some((limit, units)) => format!(
                "{} does not hold the value of {name}, {}, and Solid Edge would {}. Give a limit \
                 that holds the value, or a new value with it.",
                limit.words(units),
                shown(units, *value),
                ignored_words(limit)
            ),
            None => format!(
                "the limit asked does not hold the value of {name}, {}.",
                shown(units, *value)
            ),
        },
        LimitBlock::ValueUnread => format!(
            "the value of {name} could not be read, so whether the limit asked holds it is not \
             known."
        ),
        LimitBlock::Unreadable => format!(
            "{name} does not answer what limit it has, so no limit is put on it; limits are for \
             variables, and a named dimension has none."
        ),
        LimitBlock::NotCleared(why) => format!(
            "Solid Edge refused to remove the old limit of {name} before the change: {}.",
            safe_text(why, SHOWN_FORMULA)
        ),
    }
}

/// Why the value or the limit of the entry `name` was refused; nothing was changed.
pub(super) fn refusal_text(block: &LimitBlock, at: (&VariableSetSpec, &str)) -> String {
    format!("Refused: {} {NOTHING_SENT}\n", block_words(block, at))
}

/// Add the lines of the limit to `out`; false when the limit asked did not come out, a value
/// was not taken, or a limit held an entry back, which makes the answer an error. `own` is the
/// entry's name.
pub(super) fn append(
    out: &mut String,
    (spec, own): (&VariableSetSpec, &str),
    result: &SetResult,
) -> bool {
    let units = shown_units(spec.units, result.entry.as_ref().and_then(|e| e.units));
    let mut lines: Vec<String> = result.held.iter().map(|h| held_line(h, spec.units)).collect();
    let mut fine = lines.is_empty();
    if let Some(line) = not_taken_line(spec, result) {
        lines.push(line);
        fine = false;
    }
    match &result.limit {
        Some(done) => {
            let (more, kept) = limit_lines((spec, own), done, units);
            lines.extend(more);
            fine &= kept;
        }
        None if spec.limit.is_some() => {
            lines.push("The limit was not reported, so nothing is known of it.".to_owned());
            fine = false;
        }
        None => {}
    }
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
    fine
}

/// An entry its limit held back, with its numbers in `asked` when that suits it.
fn held_line(held: &HeldBack, asked: Option<ValueUnits>) -> String {
    let units = shown_units(asked, held.units);
    let name = safe_text(&held.name, SHOWN_NAME);
    format!(
        "Held back by its limit: {name} keeps {}, while its formula gives {}, outside its limit; \
         the model no longer follows its variables there. Change the limit of {name} (or \
         `clear_limit: true`) or the values it follows.",
        shown(units, held.value),
        shown(units, held.refused)
    )
}

/// The line that says Solid Edge did not take the value asked, when it read back another and
/// no limit held the entry back; `None` otherwise.
fn not_taken_line(spec: &VariableSetSpec, result: &SetResult) -> Option<String> {
    let Change::Value { value, units } = &spec.change else { return None };
    let entry = result.entry.as_ref()?;
    let held = entry.value?;
    if (held - database(*units, *value)).abs() <= VALUE_TOLERANCE
        || result.held.iter().any(|h| h.name == entry.name)
    {
        return None;
    }
    Some(format!(
        "Not as asked: Solid Edge holds {} at {}, not {}; it keeps the old value with no error \
         when a value is outside a limit.",
        safe_text(&entry.name, SHOWN_NAME),
        shown(*units, held),
        units.text(*value)
    ))
}

/// The lines of the limit step and whether the limit asked came out.
fn limit_lines(
    at: (&VariableSetSpec, &str),
    done: &LimitDone,
    units: ValueUnits,
) -> (Vec<String>, bool) {
    let (spec, _) = at;
    let mut lines = Vec::new();
    if done.cleared_first {
        lines.push(
            "The old limit was removed before the change, so that it could not hold the new \
             value back."
                .to_owned(),
        );
    }
    let step = match &done.put {
        Some(LimitPut::NotFound) => Some(NOT_FOUND.to_owned()),
        Some(LimitPut::NotSent(block)) => {
            Some(format!("The limit was not put: {}", block_words(block, at)))
        }
        Some(LimitPut::Sent { refused: Some(why) }) => {
            Some(format!("Solid Edge refused the limit: {}.", safe_text(why, SHOWN_FORMULA)))
        }
        Some(LimitPut::Sent { refused: None }) | None => None,
    };
    let sent = step.is_none();
    lines.extend(step);
    // After a limit that was not sent, the line only says what Solid Edge holds.
    let asked = if sent { spec.limit.as_ref() } else { None };
    let (line, kept) = state_line(asked, &done.after, units);
    lines.extend(line);
    (lines, sent && kept)
}

/// A limit as one line: `Limit: 1 in to 3 in (both allowed).`, `Allowed values: 1 in, 2 in.`.
fn limit_line(limit: &Limit, units: ValueUnits) -> String {
    match limit {
        Limit::Range(range) => format!("Limit: {}.", range.words(units)),
        Limit::Allowed(values) => format!("Allowed values: {}.", list_words(values, units)),
    }
}

/// The limit read back, and whether it is what was asked; nothing when none was asked and
/// there is none, or it was not answered.
fn state_line(
    asked: Option<&LimitAsk>,
    after: &LimitState,
    units: ValueUnits,
) -> (Option<String>, bool) {
    match (asked, after) {
        (None, LimitState::Limited(limit)) => (Some(limit_line(limit, units)), true),
        (None, LimitState::NoLimit | LimitState::Unread) => (None, true),
        (Some(LimitAsk::Clear), LimitState::NoLimit) => (Some("Limit removed.".to_owned()), true),
        (Some(LimitAsk::Put { limit, .. }), LimitState::Limited(held)) if limit.same(held) => {
            (Some(limit_line(held, units)), true)
        }
        (Some(_), LimitState::Limited(held)) => {
            (Some(format!("Not as asked: Solid Edge holds {}.", held.words(units))), false)
        }
        (Some(_), LimitState::NoLimit) => {
            (Some("Not as asked: Solid Edge holds no limit.".to_owned()), false)
        }
        (Some(_), LimitState::Unread) => {
            (Some("The limit could not be read back.".to_owned()), false)
        }
    }
}

#[cfg(test)]
mod tests;
