// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variables` text: the variable table of a part, sheet metal or assembly document, one
//! entry per line, under the result cap.

use std::fmt::Write as _;

use super::properties::{fit, more_line, not_read, quoted, range, shown, value_text};
use super::{MAX_NAME_CHARS, safe_text};
use crate::backend::properties::DocumentRead;
use crate::backend::variables::{
    MAX_FILTER_SCAN, VariableInfo, VariableQuery, VariableSource, VariableTable, units_label,
};
use crate::backend::{Backend, BackendError};

/// `se_variables` entries per call: default and maximum.
pub const VARIABLE_LIMIT: (usize, usize) = (100, 500);
/// The longest `filter` `se_variables` takes, in bytes.
pub const MAX_FILTER_BYTES: usize = 256;
/// The most characters of a formula shown.
pub const MAX_FORMULA_CHARS: usize = 1000;

/// What se_variables reads, for its wrong-kind error.
const WORKS_ON: &str = "part, sheet metal and assembly documents (also their weldment and \
                        synchronous types)";

/// One entry as a line.
fn entry_line(entry: &VariableInfo) -> String {
    let kind = entry.kind.map_or_else(|| "kind unknown".to_owned(), |k| k.label());
    let mut line =
        format!("- {}: {kind} = {}", quoted(entry.name.as_ref()), value_text(&entry.value, false));
    match entry.units {
        Some(n) => match units_label(n) {
            Some(word) => {
                let _ = write!(line, " (units: {word})");
            }
            None => {
                let _ = write!(line, " (units type {n})");
            }
        },
        None => line.push_str(" (units unknown)"),
    }
    match &entry.formula {
        Some(f) if f.chars == 0 => {}
        Some(f) => {
            let _ = write!(line, "; formula \"{}\"", shown(f, MAX_FORMULA_CHARS));
        }
        None => line.push_str("; formula unknown"),
    }
    match (entry.exposed, &entry.expose_name) {
        (Some(true), Some(name)) if name.chars > 0 => {
            let _ = write!(line, "; exposed as \"{}\"", shown(name, MAX_NAME_CHARS));
        }
        (Some(true), _) => line.push_str("; exposed (name unknown)"),
        (Some(false), _) => {}
        (None, _) => line.push_str("; exposed unknown"),
    }
    line.push('\n');
    line
}

/// `se_variables`: the entries of `read` (a window, or the matches of `filter`), as many as fit
/// in `max_chars`, the header and footer always.
///
/// # Errors
///
/// The text of an error result when nothing was read (no active document, wrong kind).
pub fn variables(
    read: &DocumentRead<VariableTable>,
    filter: Option<&str>,
    max_chars: usize,
) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_variables", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data: table } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let doc = super::properties::document_label(document);
    let total = table.total;
    let filtered = matches!((&table.filter, filter), (Some(_), Some(_)));
    let notes = |text: &mut String| {
        if table.source == VariableSource::Collection {
            text.push_str(
                "The variable table's query was not answered, so these are the variables \
                 collection's entries: variables only (no dimensions), unnamed internal ones \
                 included.\n",
            );
        }
        let n = table.unreadable;
        if n > 0 {
            let entries = if n == 1 { "entry" } else { "entries" };
            if filtered {
                let _ = writeln!(
                    text,
                    "{n} {entries} of those searched could not be read, so their names were not \
                     matched."
                );
            } else {
                let _ = writeln!(text, "{n} {entries} in this window could not be read.");
            }
        }
    };
    let units_note = "Values are Solid Edge's internal values, not converted to the document's \
                      display units.\n";
    if total == 0 {
        let mut out = format!("{doc} has no variables or dimensions in its variable table.\n");
        notes(&mut out);
        return Ok(out);
    }
    let offset = table.offset;
    // The list the window is taken from: every entry (by table position), or the matches (by
    // match number).
    let (listed, nouns, what) = match (&table.filter, filter) {
        (Some(scan), Some(f)) => {
            let mut what = format!(
                "{} of {total} entr{} match \"{}\"",
                scan.matched,
                if total == 1 { "y" } else { "ies" },
                safe_text(f, MAX_NAME_CHARS)
            );
            if scan.scanned < total {
                let _ = write!(
                    what,
                    " (only the first {} entries were searched; at most {MAX_FILTER_SCAN} are)",
                    scan.scanned
                );
            }
            (scan.matched, "matches", what)
        }
        _ => (total, "entries", format!("{total} entr{}", if total == 1 { "y" } else { "ies" })),
    };
    let noun = if filtered { "match" } else { "entry" };
    if table.entries.is_empty() {
        if listed == 0 || offset >= listed {
            let mut out = if listed == 0 {
                format!("Variable table of {doc}: {what}.\n")
            } else {
                format!(
                    "Variable table of {doc}: {what}; none at offset {offset} (offsets run from 0 \
                     to {}).\n",
                    listed.saturating_sub(1)
                )
            };
            notes(&mut out);
            return Ok(out);
        }
        // A window in range whose entries could none be read: say so and go on after it.
        let end = table.end.clamp(offset, listed);
        let mut out = format!(
            "Variable table of {doc}: {what}{}\nNo entry in this window could be read.\n",
            range(noun, nouns, offset, end, listed)
        );
        out.push_str(&more_line(nouns, end, listed, false));
        notes(&mut out);
        return Ok(out);
    }
    // The position after the first `shown` rows: unfiltered, after the last row's table
    // position, or after the whole window read when every row is shown (unreadable entries
    // after the last row included); filtered, after the last match shown.
    let end_after = |shown: usize| -> usize {
        if filtered {
            return offset.saturating_add(shown);
        }
        if shown >= table.entries.len() {
            return table.end.max(offset);
        }
        shown
            .checked_sub(1)
            .and_then(|last| table.entries.get(last))
            .map_or(offset, |e| e.position.saturating_add(1))
    };
    let rows: Vec<String> = table.entries.iter().map(entry_line).collect();
    let header = |shown: usize| {
        format!(
            "Variable table of {doc}: {what}{}\n{units_note}",
            range(noun, nouns, offset, end_after(shown).min(listed), listed)
        )
    };
    let footer = |shown: usize, cut: bool| {
        let mut text = more_line(nouns, end_after(shown), listed, cut);
        notes(&mut text);
        text
    };
    Ok(fit(&header, &rows, &footer, max_chars))
}

/// The variable table of the document `document` names (or the active one), rendered within
/// `max_chars`. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    query: &VariableQuery,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match super::properties::resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    let read = backend.variables(&target, query)?;
    Ok(variables(&read, query.filter.as_deref(), max_chars))
}

#[cfg(test)]
mod tests;
