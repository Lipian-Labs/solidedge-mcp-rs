// SPDX-License-Identifier: MIT OR Apache-2.0
//! The exposure and comment `se_variable_set` sets: its checked arguments, the dry-run words
//! and the lines of the answer, each written from what Solid Edge held when it was read back.

use std::fmt::Write as _;

use super::{SHOWN_FORMULA, VariableSetArgs, entry_line};
use crate::backend::variable_set::marks::implicit_name;
use crate::backend::variable_set::{
    ExposeBlock, Marks, MarksDone, MarksState, SetResult, VariableSetDone, VariableSetSpec,
};
use crate::live::safe_text;

/// What is said when nothing was put.
const NOTHING_PUT: &str = "Nothing was put for the exposure or the comment.";

/// The checked exposure and comment of the arguments.
///
/// # Errors
///
/// The text of an error result.
pub(super) fn marks_of(args: &VariableSetArgs) -> Result<Marks, String> {
    Marks::new(args.expose, args.expose_name.as_deref(), args.comment.as_deref())
}

/// `text` in quotes, safe to show.
fn quoted(text: &str) -> String {
    format!("\"{}\"", safe_text(text, SHOWN_FORMULA))
}

/// The dry-run sentences of the exposure and comment; empty when none is asked.
pub(super) fn summary(marks: &Marks) -> String {
    let mut out = String::new();
    match (&marks.expose_name, marks.expose) {
        (Some(name), _) => {
            let _ = write!(out, " `ExposeName` would be put to {}, which exposes it", quoted(name));
        }
        (None, Some(true)) => out.push_str(
            " `Expose` would be put to 1: it is exposed under the exposed name it has, or its \
             own name when it has none",
        ),
        (None, Some(false)) => out.push_str(
            " `Expose` would be put to 0: it is no longer exposed and keeps its exposed name.",
        ),
        (None, None) => {}
    }
    if marks.exposes() {
        out.push_str(
            "; before anything is changed, the exposed names of the other entries are read, and \
             a name one of them has is refused.",
        );
    }
    match marks.comment.as_deref() {
        Some("") => out.push_str(" Its comment would be cleared."),
        Some(comment) => {
            let _ = write!(out, " Its comment would be set to {}.", quoted(comment));
        }
        None => {}
    }
    out
}

/// The dry-run summary of a request that sets only the exposure or the comment.
pub(super) fn kept_summary(spec: &VariableSetSpec) -> String {
    format!(
        "{} in {} would keep its value and formula; it must be an existing variable or named \
         dimension.{}",
        spec.name,
        spec.document,
        summary(&spec.marks)
    )
}

/// The first lines of the answer to a request that sets only the exposure or the comment.
pub(super) fn kept_text(
    spec: &VariableSetSpec,
    done: &VariableSetDone,
    result: &SetResult,
) -> String {
    let mut out = format!("{} in {} keeps its value and formula.\n", done.name, spec.document);
    match &result.entry {
        Some(entry) => {
            let _ = writeln!(out, "Now: {}.", entry_line(entry));
        }
        None => out.push_str("It could not be read back.\n"),
    }
    out
}

/// What is said when the name is not in the table and nothing was given to add it with.
pub(super) fn not_there_text(spec: &VariableSetSpec, name: &str) -> String {
    format!(
        "Refused: {} has no variable or named dimension {name}, and `expose`, `expose_name` and \
         `comment` are for one that exists. Give `formula` or `value` with `units` to add it. \
         Nothing changed.\n",
        spec.document
    )
}

/// Add the lines of the exposure and comment to `out`; false when what was asked did not
/// come out, which makes the answer an error. `own` is the entry's name.
pub(super) fn append(
    out: &mut String,
    (spec, own): (&VariableSetSpec, &str),
    result: &SetResult,
) -> bool {
    if spec.marks.is_empty() {
        return true;
    }
    let (text, fine) = match &result.marks {
        Some(MarksDone::Put { before, after, refused }) => {
            let (mut lines, kept) = put_lines(&spec.marks, (before, after), own);
            for why in refused.iter().rev() {
                lines.insert(0, format!("Solid Edge refused: {}.", safe_text(why, SHOWN_FORMULA)));
            }
            (lines.join("\n"), kept && refused.is_empty())
        }
        Some(MarksDone::NotFound) => {
            (format!("The entry could not be found again after the change. {NOTHING_PUT}"), false)
        }
        None => (format!("The exposure and the comment were not reported. {NOTHING_PUT}"), false),
    };
    out.push_str(&text);
    out.push('\n');
    fine
}

/// Why the entry `name` cannot be exposed as asked; nothing was sent.
pub(super) fn blocked_text(block: &ExposeBlock, name: &str) -> String {
    let why = match block {
        ExposeBlock::Taken { name: wanted, by } => format!(
            "{} is already the exposed name of {}, and Solid Edge takes an exposed name once. \
             Give another `expose_name`.",
            quoted(wanted),
            safe_text(by, 100)
        ),
        ExposeBlock::Unchecked { read, total: Some(total) } => format!(
            "{read} of the {total} entries of the variable table answered whether they are \
             exposed and under which name, so a name that is in use could not be ruled out, and \
             Solid Edge shows a message box for one."
        ),
        ExposeBlock::Unchecked { total: None, .. } => "the entries of the variable table could \
             not be listed, so an exposed name that is in use could not be ruled out, and Solid \
             Edge shows a message box for one."
            .to_owned(),
        ExposeBlock::OwnNameUnread => format!(
            "the exposed name {name} has now could not be read, so the name `expose: true` \
             would expose it under is not known. Give `expose_name`."
        ),
    };
    format!("Refused: {why} Nothing was sent to Solid Edge and nothing changed.\n")
}

/// The lines of what was put, from the read-back, and whether it is what was asked. `own` is
/// the entry's name.
fn put_lines(
    marks: &Marks,
    (before, after): (&MarksState, &MarksState),
    own: &str,
) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut fine = true;
    if marks.asks_exposure() {
        let implicit = implicit_name(before.expose_name.as_deref(), own);
        let asked = marks.expose_name.clone().or(implicit);
        let (line, kept) = exposure_line(marks.exposes(), asked.as_deref(), after);
        lines.push(line);
        fine &= kept;
    }
    if let Some(asked) = marks.comment.as_deref() {
        let (line, kept) = comment_line(asked, after.comment.as_deref());
        lines.push(line);
        fine &= kept;
    }
    (lines, fine)
}

/// The exposed name read back, in quotes; in words when it is empty or was not answered.
fn held_name(after: &MarksState) -> String {
    match after.expose_name.as_deref() {
        Some("") => "an empty name".to_owned(),
        Some(name) => quoted(name),
        None => "a name that could not be read back".to_owned(),
    }
}

/// The exposure read back, and whether it is what was asked: exposed or not (`exposes`), and
/// under `name`, the name asked for or the one `expose: true` alone gives; `None` when that
/// name is not known.
fn exposure_line(exposes: bool, name: Option<&str>, after: &MarksState) -> (String, bool) {
    let held = held_name(after);
    if !exposes {
        return match after.exposed {
            Some(false) if after.expose_name.as_deref().is_some_and(|n| !n.is_empty()) => {
                (format!("No longer exposed; its exposed name {held} is kept."), true)
            }
            Some(false) => ("No longer exposed.".to_owned(), true),
            Some(true) => (format!("Not as asked: Solid Edge still exposes it as {held}."), false),
            None => ("Whether it is still exposed could not be read back.".to_owned(), false),
        };
    }
    if after.exposed != Some(true) {
        let line = format!(
            "Not as asked: Solid Edge does not report it as exposed; its exposed name is {held}."
        );
        return (line, false);
    }
    let read = after.expose_name.as_deref().map(str::trim);
    match name {
        Some(name) if read == Some(name) => (format!("Exposed as {held}."), true),
        Some(name) => {
            let line =
                format!("Not as asked: Solid Edge exposes it as {held}, not as {}.", quoted(name));
            (line, false)
        }
        None => {
            let line = format!(
                "Exposed, but the exposed name it had before could not be read, so the name \
                 could not be checked; Solid Edge exposes it as {held}."
            );
            (line, false)
        }
    }
}

/// The comment read back, and whether it is what was asked.
fn comment_line(asked: &str, held: Option<&str>) -> (String, bool) {
    match held {
        Some(text) if text == asked && asked.is_empty() => ("Comment cleared.".to_owned(), true),
        Some(text) if text == asked => (format!("Comment set to {}.", quoted(text)), true),
        Some("") => ("Not as asked: Solid Edge holds no comment.".to_owned(), false),
        Some(text) => {
            (format!("Not as asked: Solid Edge holds the comment {}.", quoted(text)), false)
        }
        None => ("The comment could not be read back.".to_owned(), false),
    }
}

#[cfg(test)]
mod tests;
