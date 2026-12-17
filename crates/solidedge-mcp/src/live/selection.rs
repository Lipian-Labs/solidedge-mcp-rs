// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_selection`: its arguments and the text of a [`Selection`], and what `se_features`
//! shares with it (a type number in words, a row's name). The document is chosen by
//! [`resolve`](super::properties::resolve), as for every tool that reads one document.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::properties::{document_label, fit, more_line, not_read, plural, quoted, range, resolve};
use crate::backend::properties::{DocumentRead, Page, Text};
use crate::backend::selection::{SelectedItem, Selection, type_word};
use crate::backend::{Backend, BackendError};

/// `se_selection` objects per call: default and maximum.
pub const SELECTION_LIMIT: (usize, usize) = (100, 500);
/// What `se_selection` reads, for its wrong-kind error.
const WORKS_ON: &str = "documents of every type except the viewer types and the unspecified type";

/// Input of `se_selection`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SelectionArgs {
    /// The document: its name as se_documents lists it (whole, ignoring case) or its full
    /// path; leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// The most selected objects to list (default 100, at most 500).
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
    /// The first one to list, 0-based (default 0); the answer says which offset gets the next.
    pub offset: Option<u32>,
}

/// A `Type` number as shown: its word, "object type N" for a number without one, "type
/// unknown" when not answered.
pub(crate) fn type_text(number: Option<i64>) -> String {
    match number {
        None => "type unknown".to_owned(),
        Some(n) => type_word(n).map_or_else(|| format!("object type {n}"), str::to_owned),
    }
}

/// Whether a type number is shown raw.
pub(crate) fn is_raw(number: Option<i64>) -> bool {
    number.is_some_and(|n| type_word(n).is_none())
}

/// The footer note for rows whose type is shown raw.
pub(crate) const RAW_NOTE: &str = "\"object type N\" is a type number this server has no word \
                                   for; se_api_enum with `value` set to it names the constant.\n";

/// A row's name: quoted and made safe, or `none` when there is none (or it is empty).
fn shown_name(name: Option<&Text>, none: &str) -> String {
    match name {
        Some(text) if text.chars > 0 => quoted(Some(text)),
        _ => none.to_owned(),
    }
}

/// One selected object as a line, its position 1-based.
fn item_line(item: &SelectedItem) -> String {
    let at = item.position.saturating_add(1);
    if !item.read {
        return format!("- {at} (Solid Edge did not return this object)\n");
    }
    format!(
        "- {at} {}: {}\n",
        shown_name(item.name.as_ref(), "(unnamed)"),
        type_text(item.type_number)
    )
}

/// `se_selection`: the objects of `read` (a window of the selection), as many as fit in
/// `max_chars` with the header and the footer, which always fit. The footer says where to go
/// on (after the last row shown) and how many rows shown Solid Edge did not return.
///
/// # Errors
///
/// The text of an error result when nothing was read (no active document, wrong kind).
pub fn selection(read: &DocumentRead<Selection>, max_chars: usize) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_selection", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let doc = document_label(document);
    let total = data.total;
    if total == 0 {
        return Ok(format!("Nothing is selected in {doc}.\n"));
    }
    let offset = data.offset;
    if data.items.is_empty() {
        return Ok(format!(
            "{total} object{} selected in {doc}; none at offset {offset} (offsets run from 0 \
             to {}).\n",
            if total == 1 { " is" } else { "s are" },
            total.saturating_sub(1)
        ));
    }
    let rows: Vec<String> = data.items.iter().map(item_line).collect();
    let header = |shown: usize| {
        format!(
            "Selection in {doc}: {total} object{} selected{}\n",
            plural(total),
            range("object", "objects", offset, offset.saturating_add(shown), total)
        )
    };
    let footer = |shown: usize, cut: bool| {
        let mut text = more_line("objects", offset.saturating_add(shown), total, cut);
        let rows = data.items.iter().take(shown);
        let unread = rows.clone().filter(|i| !i.read).count();
        if unread > 0 {
            let _ = writeln!(
                text,
                "{unread} object{} shown could not be read; each keeps its place.",
                plural(unread)
            );
        }
        if rows.clone().any(|i| is_raw(i.type_number)) {
            text.push_str(RAW_NOTE);
        }
        text
    };
    Ok(fit(&header, &rows, &footer, max_chars))
}

/// What is selected in the document `document` names (or the active one), rendered within
/// `max_chars`. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    page: Page,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    let read = backend.selection(&target, page)?;
    Ok(selection(&read, max_chars))
}

#[cfg(test)]
mod tests;
