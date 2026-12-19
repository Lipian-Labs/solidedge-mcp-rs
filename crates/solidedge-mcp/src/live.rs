// SPDX-License-Identifier: MIT OR Apache-2.0
//! The live tools' text: `se_status`, `se_documents` and `se_document` rendered from the
//! [`Backend`](crate::backend::Backend)'s plain data, in the plain style of [`crate::render`];
//! plus the document-name rules (Windows file-name comparison, escaping of odd names) and the
//! choice of one document by name. The occurrence tree and the bill of materials are in
//! [`occurrences`] and [`bom`]; the selection and the feature list in [`selection`] and
//! [`features`]; the generic `se_get`, `se_call` and `se_release` in [`generic`], and
//! `se_items` in [`items`].

use std::fmt::Write as _;
use std::path::Path;

use crate::backend::{
    ActiveDocument, AppStatus, BackendError, DialogInfo, DocumentInfo, DocumentKind, DocumentList,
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
    /// The audit log folder, `None` when the log is off.
    pub audit: Option<&'a Path>,
    /// The `Alerts:` line after its label, `None` when no tool is guarded (`crate::alerts`).
    pub alerts: Option<&'a str>,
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
    let audit = facts.audit.map_or_else(|| "off".to_owned(), |folder| folder.display().to_string());
    let _ = writeln!(out, "Audit log: {audit}");
    if let Some(alerts) = facts.alerts {
        let _ = writeln!(out, "Alerts: {alerts}");
    }
}

/// How a dialog shows in a successful `se_status`.
fn dialog_line(dialog: &DialogInfo) -> String {
    match dialog {
        DialogInfo::None => "none open".to_owned(),
        DialogInfo::Modal { .. } => {
            format!("{} is open; Solid Edge waits until it is closed", dialog_name(dialog))
        }
        DialogInfo::Disabled => "none found, but the main window is disabled".to_owned(),
        DialogInfo::Hung => "unknown; the main window is not responding".to_owned(),
        DialogInfo::Unknown { reason } => format!("unknown ({})", safe_text(reason, 200)),
    }
}

/// A modal dialog as `"title" (window class C)`; the strings come from another program.
fn dialog_name(dialog: &DialogInfo) -> String {
    match dialog {
        DialogInfo::Modal { title, title_cut, class } => format!(
            "a dialog titled \"{}{}\" (window class {})",
            safe_text(title, MAX_NAME_CHARS),
            if *title_cut { "..." } else { "" },
            safe_text(class, 64)
        ),
        _ => "no dialog".to_owned(),
    }
}

/// What to tell after Solid Edge was busy or did not answer, from what the dialog probe found.
/// It never claims a dialog the probe did not see.
#[must_use]
pub fn dialog_advice(dialog: &DialogInfo) -> String {
    match dialog {
        DialogInfo::Modal { .. } => {
            format!("Solid Edge is showing {}; close it, then try again.", dialog_name(dialog))
        }
        DialogInfo::Disabled => "Its main window is disabled, though no dialog of it was found; \
                                 finish what is open in Solid Edge, then try again."
            .to_owned(),
        DialogInfo::Hung => {
            "Its main window is not responding; wait until it responds, then try again.".to_owned()
        }
        DialogInfo::None => "No dialog was detected; it may be busy with a long operation. Try \
                             again when it is idle."
            .to_owned(),
        DialogInfo::Unknown { reason } => format!(
            "Whether a dialog is open is unknown ({}). Try again when it is idle.",
            safe_text(reason, 200)
        ),
    }
}

/// The text of an error result for a failed live call: the error, and for a busy or silent
/// Solid Edge what the dialog probe (`dialog`, taken after the failure) found.
#[must_use]
pub fn error_text(error: &BackendError, dialog: Option<&DialogInfo>) -> String {
    match dialog {
        Some(dialog) if error.is_unresponsive() => format!("{error} {}", dialog_advice(dialog)),
        _ => error.to_string(),
    }
}

/// `se_status`. `dialog` is the probe taken after a failed call (busy or timeout). `Err` (an
/// error result) only for failures that are not a state of Solid Edge.
///
/// # Errors
///
/// The text of an error result for [`BackendError::NotFound`], [`BackendError::Unsupported`]
/// and [`BackendError::Failed`].
pub fn status(
    result: &Result<AppStatus, BackendError>,
    dialog: Option<&DialogInfo>,
    facts: &ServerFacts<'_>,
) -> Result<String, String> {
    let mut out = String::new();
    let advice = || dialog.map_or_else(|| "Try again when it is idle.".to_owned(), dialog_advice);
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
            let _ = writeln!(out, "Dialog: {}", dialog_line(&app.dialog));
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
            let _ = writeln!(out, "{}", advice());
            facts_lines(&mut out, facts);
        }
        Err(BackendError::Timeout { what, waited }) => {
            let _ = writeln!(
                out,
                "Solid Edge: no answer to {what} within {} ms ({}).",
                waited.as_millis(),
                crate::backend::TIMEOUT_ENV
            );
            let _ = writeln!(out, "{}", advice());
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

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// `se_documents`: the documents of `list` (a window starting at `list.offset`), one per line,
/// as many as fit in `max_chars` characters with the header and footer, which always fit. The
/// footer gives the `offset` of the next document not shown.
#[must_use]
pub fn documents(list: &DocumentList, max_chars: usize) -> String {
    let total = list.total;
    if total == 0 {
        return "No documents are open in Solid Edge.\n".to_owned();
    }
    let offset = list.offset;
    if list.items.is_empty() {
        return format!(
            "{total} open document{}; none at offset {offset} (offsets run from 0 to {}).\n",
            plural(total),
            total.saturating_sub(1)
        );
    }
    let header = |shown: usize| {
        let first = offset.saturating_add(1);
        let last = offset.saturating_add(shown);
        if offset == 0 && shown == total {
            format!("{total} open document{}:\n", plural(total))
        } else if shown == 1 {
            format!("{total} open documents; document {first} (offset {offset}):\n")
        } else {
            format!("{total} open documents; documents {first} to {last} (offset {offset}):\n")
        }
    };
    let footer = |shown: usize, cut: bool| {
        let next = offset.saturating_add(shown);
        let mut text = String::new();
        if next < total {
            let _ = writeln!(
                text,
                "More: documents {} to {total} are not shown{}; call again with offset={next}.",
                next.saturating_add(1),
                if cut { " (this answer reached its size limit)" } else { "" }
            );
        }
        text.push_str("Next: se_document with `name` shows one document with its full path.\n");
        text
    };
    let rows: Vec<String> = list.items.iter().map(|d| format!("{}\n", document_line(d))).collect();
    let chars = |s: &str| s.chars().count();
    // As many rows as fit with their header and footer; at least one.
    let mut shown = 1usize;
    let mut body = chars(rows.first().map_or("", String::as_str));
    for row in rows.iter().skip(1) {
        let more = shown.saturating_add(1);
        let body_more = body.saturating_add(chars(row));
        let cut = more < rows.len();
        let size = chars(&header(more))
            .saturating_add(body_more)
            .saturating_add(chars(&footer(more, cut)));
        if size > max_chars {
            break;
        }
        shown = more;
        body = body_more;
    }
    let mut out = header(shown);
    for row in rows.iter().take(shown) {
        out.push_str(row);
    }
    out.push_str(&footer(shown, shown < rows.len()));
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
    let _ = writeln!(out, "Full path: {}", shown_path(doc.full_path.as_deref()));
    out
}

fn shown_path(path: Option<&str>) -> String {
    match path {
        None => "unknown".to_owned(),
        Some("") => "none (never saved)".to_owned(),
        Some(p) => safe_text(p, MAX_PATH_CHARS),
    }
}

/// "3 of the 5 open documents were searched (1 could not be read)", for a search over `read`
/// documents whose field was known, of `list`.
fn searched_note(list: &DocumentList, read: usize, unread: usize) -> String {
    let mut note = format!("{read} of the {} open documents were searched", list.total);
    if unread > 0 {
        let _ = write!(note, " ({unread} could not be read)");
    }
    note
}

/// The one document `name` names: a file name, or a full path when it holds `\` or `/`,
/// compared by [`same_file_name`]. A full path names one document (Solid Edge does not open a
/// file twice); a bare name is unique only when no document went unsearched: when `list` is
/// incomplete (cut, or with documents or names that could not be read) a single match is
/// refused with the number searched and its full path to use instead. `Err` is the text of an
/// error result, listing at most [`MAX_LISTED`] names or paths.
///
/// # Errors
///
/// When no document, more than one, or one of an incomplete list matches.
pub fn select<'a>(list: &'a DocumentList, name: &str) -> Result<&'a DocumentInfo, String> {
    let by_path = name.contains(['\\', '/']);
    let field = |doc: &'a DocumentInfo| {
        if by_path { doc.full_path.as_deref() } else { doc.name.as_deref() }
    };
    let matches: Vec<&DocumentInfo> = list
        .items
        .iter()
        .filter(|doc| field(doc).is_some_and(|f| same_file_name(f, name)))
        .collect();
    let unread = list.items.iter().filter(|doc| field(doc).is_none()).count();
    let read = list.items.len().saturating_sub(unread);
    let complete = list.is_complete() && unread == 0;
    let shown_name = safe_text(name, MAX_NAME_CHARS);
    match matches.as_slice() {
        [one] if complete || by_path => Ok(one),
        [one] => Err(format!(
            "\"{shown_name}\" matches one open document, but only {}, so another may have the \
             same name. Call again with `name` set to its full path: {}",
            searched_note(list, read, unread),
            shown_path(one.full_path.as_deref())
        )),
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
            if !complete {
                let _ = write!(out, " Only {}.", searched_note(list, read, unread));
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
                    Some(_) => "(never saved: no full path; close or save one to tell them \
                                apart)"
                        .to_owned(),
                    None => "(full path unknown)".to_owned(),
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

pub mod bom;
pub mod cutouts;
pub mod data_files;
pub mod drawing;
pub mod drives;
pub mod export;
pub mod features;
pub mod generic;
pub mod holes;
pub mod items;
pub mod lifecycle;
pub mod links;
pub mod modeling;
pub mod occurrences;
pub mod planes;
pub mod properties;
pub mod selection;
pub mod suppress;
pub mod sweep;
pub mod variable_set;
pub mod variables;
pub mod view;

#[cfg(test)]
mod tests;
