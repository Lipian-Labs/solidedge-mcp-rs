// SPDX-License-Identifier: MIT OR Apache-2.0
//! The live tools' text: `se_status`, `se_documents` and `se_document` rendered from the
//! [`Backend`](crate::backend::Backend)'s plain data, in the plain style of [`crate::render`];
//! plus the document-name rules (Windows file-name comparison, escaping of odd names) and the
//! choice of one document by name.

use std::fmt::Write as _;

use crate::backend::{
    ActiveDocument, AppStatus, BackendError, DocumentInfo, DocumentKind, DocumentList,
};
use crate::mode::Mode;

/// The most characters of a document name shown; longer names are cut with a note.
pub const MAX_NAME_CHARS: usize = 260;
/// The most characters of a full path shown.
pub const MAX_PATH_CHARS: usize = 1024;
/// The most names (or paths) an error lists.
pub const MAX_LISTED: usize = 20;

/// `a` and `b` are the same file name by Windows rules: equal after upper-casing each
/// character on its own (simple case mapping, so "ß" does not become "SS"), with `/` read as
/// `\`. An approximation of the file system's own upcase table, which it matches for letters
/// with a one-character upper case.
#[must_use]
pub fn same_file_name(a: &str, b: &str) -> bool {
    fn fold(c: char) -> char {
        if c == '/' {
            return '\\';
        }
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(u), None) => u,
            _ => c,
        }
    }
    a.chars().map(fold).eq(b.chars().map(fold))
}

/// Characters that are shown escaped: controls, and invisible format characters that could
/// hide or reorder text (zero-width and bidirectional marks, the byte-order mark).
fn escaped(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

/// `text` safe to show: escaped characters as `\u{1b}`, a double quote as `\"`, cut to `max`
/// characters with a note giving the full length.
#[must_use]
pub fn safe_text(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut shown = 0usize;
    for c in text.chars() {
        if shown >= max {
            let _ = write!(out, "... ({} characters in all)", text.chars().count());
            return out;
        }
        if escaped(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else if c == '"' {
            out.push_str("\\\"");
        } else {
            out.push(c);
        }
        shown = shown.saturating_add(1);
    }
    out
}

/// A document name in double quotes, made safe; "(name unknown)" when Solid Edge did not say.
#[must_use]
pub fn quoted_name(name: Option<&str>) -> String {
    match name {
        Some(n) => format!("\"{}\"", safe_text(n, MAX_NAME_CHARS)),
        None => "(name unknown)".to_owned(),
    }
}

fn kind_label(kind: Option<DocumentKind>) -> String {
    kind.map_or_else(|| "type unknown".to_owned(), DocumentKind::label)
}

fn yes_no(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

/// Whether the API index is there, for `se_status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexState {
    /// It opens.
    Present,
    /// No index file.
    Missing,
    /// A file that is not a readable index of this version.
    Unreadable,
}

/// What `se_status` shows besides Solid Edge's own state.
#[derive(Debug, Clone)]
pub struct ServerFacts<'a> {
    /// The permission mode.
    pub mode: Mode,
    /// The API index.
    pub index: IndexState,
    /// The command that builds the index.
    pub build_command: &'a str,
}

fn facts_lines(out: &mut String, facts: &ServerFacts<'_>) {
    let _ = writeln!(out, "Permission mode: {}", facts.mode.as_str());
    let index = match facts.index {
        IndexState::Present => "present (the se_api_* lookup tools answer from it)".to_owned(),
        IndexState::Missing => format!("not built yet; build it with: {}", facts.build_command),
        IndexState::Unreadable => format!(
            "unreadable or built by another version; rebuild it with: {}",
            facts.build_command
        ),
    };
    let _ = writeln!(out, "API index: {index}");
}

/// `se_status`. `Err` (an error result) only for failures that are not a state of Solid Edge.
///
/// # Errors
///
/// The text of an error result for [`BackendError::NotFound`], [`BackendError::Unsupported`]
/// and [`BackendError::Failed`].
pub fn status(
    result: &Result<AppStatus, BackendError>,
    facts: &ServerFacts<'_>,
) -> Result<String, String> {
    let mut out = String::new();
    match result {
        Ok(app) => {
            out.push_str("Solid Edge: running, attached.\n");
            let name = app
                .name
                .as_deref()
                .map_or_else(|| "unknown".to_owned(), |n| safe_text(n, MAX_NAME_CHARS));
            let version = app
                .version
                .as_deref()
                .map_or_else(|| "unknown".to_owned(), |v| safe_text(v, MAX_NAME_CHARS));
            let _ = writeln!(out, "Application: {name}, version {version}");
            let _ = writeln!(out, "Visible: {}", yes_no(app.visible));
            let active = match &app.active {
                ActiveDocument::None => "none".to_owned(),
                ActiveDocument::Unknown => "unknown".to_owned(),
                ActiveDocument::Some { name, kind } => {
                    format!("{} ({})", quoted_name(name.as_deref()), kind_label(*kind))
                }
            };
            let _ = writeln!(out, "Active document: {active}");
            let count = app.document_count.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
            let _ = writeln!(out, "Open documents: {count}");
            facts_lines(&mut out, facts);
            out.push_str(
                "Next: se_documents lists the open documents; se_document shows one (the active \
                 one by default) with its full path.\n",
            );
        }
        Err(BackendError::NotRunning { detail }) => {
            let _ = writeln!(out, "Solid Edge: not running ({detail}).");
            out.push_str(
                "Start Solid Edge, then call se_status again; this server never starts it.\n",
            );
            facts_lines(&mut out, facts);
        }
        Err(BackendError::Busy { detail }) => {
            let _ = writeln!(out, "Solid Edge: busy ({detail}).");
            out.push_str(
                "It may be working or showing a dialog. Finish or close what is open in Solid \
                 Edge, then call se_status again.\n",
            );
            facts_lines(&mut out, facts);
        }
        Err(BackendError::Timeout { what, waited }) => {
            let _ = writeln!(
                out,
                "Solid Edge: no answer to {what} within {} ms ({}).",
                waited.as_millis(),
                crate::backend::TIMEOUT_ENV
            );
            out.push_str(
                "It may be busy or showing a dialog; call se_status again when it is idle.\n",
            );
            facts_lines(&mut out, facts);
        }
        Err(BackendError::Disconnected { detail }) => {
            let _ = writeln!(out, "Solid Edge: connection lost ({detail}).");
            out.push_str(
                "It may have closed. Call se_status again: it attaches again when Solid Edge \
                 is running.\n",
            );
            facts_lines(&mut out, facts);
        }
        Err(other) => return Err(other.to_string()),
    }
    Ok(out)
}

fn document_line(doc: &DocumentInfo) -> String {
    let mut line = format!("- {}: {}", quoted_name(doc.name.as_deref()), kind_label(doc.kind));
    for (value, yes, unknown) in [
        (doc.active, "active", "active unknown"),
        (doc.modified, "modified", "modified unknown"),
        (doc.read_only, "read-only", "read-only unknown"),
    ] {
        match value {
            Some(true) => {
                let _ = write!(line, ", {yes}");
            }
            Some(false) => {}
            None => {
                let _ = write!(line, ", {unknown}");
            }
        }
    }
    line
}

/// `se_documents`: one line per document, a note when the list was cut at `limit` (whose
/// largest value is `max_limit`).
#[must_use]
pub fn documents(list: &DocumentList, max_limit: usize) -> String {
    if list.total == 0 {
        return "No documents are open in Solid Edge.\n".to_owned();
    }
    let mut out = if list.total == 1 {
        "1 open document:\n".to_owned()
    } else {
        format!("{} open documents:\n", list.total)
    };
    for doc in &list.items {
        out.push_str(&document_line(doc));
        out.push('\n');
    }
    let shown = list.items.len();
    if shown < list.total {
        if shown < max_limit {
            let _ = writeln!(
                out,
                "Showing the first {shown} of {}. Call again with a larger `limit` (at most \
                 {max_limit}) to see more.",
                list.total
            );
        } else {
            let _ = writeln!(
                out,
                "Showing the first {shown} of {}; that is the most one call lists.",
                list.total
            );
        }
    }
    out.push_str("Next: se_document with `name` shows one document with its full path.\n");
    out
}

/// `se_document`: one document with its full path.
#[must_use]
pub fn document(doc: &DocumentInfo) -> String {
    let mut out = format!("Document {}\n", quoted_name(doc.name.as_deref()));
    let _ = writeln!(out, "Type: {}", kind_label(doc.kind));
    let _ = writeln!(out, "Active: {}", yes_no(doc.active));
    let _ = writeln!(out, "Modified: {}", yes_no(doc.modified));
    let _ = writeln!(out, "Read-only: {}", yes_no(doc.read_only));
    let path = match doc.full_path.as_deref() {
        None => "unknown".to_owned(),
        Some("") => "none (never saved)".to_owned(),
        Some(p) => safe_text(p, MAX_PATH_CHARS),
    };
    let _ = writeln!(out, "Full path: {path}");
    out
}

/// The one document `name` names: a file name, or a full path when it holds `\` or `/`,
/// compared by [`same_file_name`]. `Err` is the text of an error result naming the open
/// documents (or, when the name is ambiguous, the matches' full paths), capped at
/// [`MAX_LISTED`].
///
/// # Errors
///
/// When no document or more than one matches.
pub fn select<'a>(list: &'a DocumentList, name: &str) -> Result<&'a DocumentInfo, String> {
    let by_path = name.contains(['\\', '/']);
    let matches: Vec<&DocumentInfo> = list
        .items
        .iter()
        .filter(|doc| {
            let field = if by_path { doc.full_path.as_deref() } else { doc.name.as_deref() };
            field.is_some_and(|f| same_file_name(f, name))
        })
        .collect();
    let shown_name = safe_text(name, MAX_NAME_CHARS);
    match matches.as_slice() {
        [one] => Ok(one),
        [] => {
            if list.total == 0 {
                return Err(format!(
                    "No open document is named \"{shown_name}\": no documents are open in Solid \
                     Edge."
                ));
            }
            let what = if by_path { "has the full path" } else { "is named" };
            let mut out = format!("No open document {what} \"{shown_name}\". Open documents: ");
            let names: Vec<String> = list
                .items
                .iter()
                .take(MAX_LISTED)
                .map(|d| quoted_name(d.name.as_deref()))
                .collect();
            out.push_str(&names.join(", "));
            let rest = list.total.saturating_sub(names.len());
            if rest > 0 {
                let _ = write!(out, " and {rest} more");
            }
            out.push('.');
            if list.items.len() < list.total {
                let _ = write!(
                    out,
                    " Only the first {} of {} open documents were searched.",
                    list.items.len(),
                    list.total
                );
            }
            out.push_str(" Names are compared whole, ignoring case; se_documents lists them.");
            Err(out)
        }
        many => {
            let mut out = format!(
                "\"{shown_name}\" names {} open documents. Call again with `name` set to one of \
                 their full paths:\n",
                many.len()
            );
            for doc in many.iter().take(MAX_LISTED) {
                let path = match doc.full_path.as_deref() {
                    Some(p) if !p.is_empty() => safe_text(p, MAX_PATH_CHARS),
                    _ => "(full path unknown)".to_owned(),
                };
                let _ = writeln!(out, "- {path}");
            }
            let rest = many.len().saturating_sub(MAX_LISTED);
            if rest > 0 {
                let _ = writeln!(out, "and {rest} more.");
            }
            Err(out)
        }
    }
}

#[cfg(test)]
mod tests;
