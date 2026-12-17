// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_properties` text, and what `se_variables` shares with it: choosing the document a call
//! reads (by name or full path through [`super::select`], or the active one), values in words,
//! and fitting rows under the result cap with a header and a footer that always survive.

use std::fmt::Write as _;

use se_com::automation::OleDate;

use super::{MAX_NAME_CHARS, quoted_name, safe_text, select};
use crate::backend::properties::{
    DocumentHeader, DocumentRead, FieldValue, MAX_DOCUMENTS_SEARCHED, MAX_SETS_SEARCHED, Page,
    PropertyList, PropertySetList, SetLookup, Text,
};
use crate::backend::{Backend, BackendError, DocumentInfo, DocumentRef, ListOptions};

/// `se_properties` rows per call: default and maximum (property sets, or one set's
/// properties).
pub const PROPERTY_LIMIT: (usize, usize) = (100, 500);
/// The most characters of one value shown; longer values are cut with a note.
pub const MAX_VALUE_CHARS: usize = 1000;
/// The longest `set` `se_properties` takes, in bytes.
pub const MAX_SET_NAME_BYTES: usize = 256;

/// `text` made safe and cut to `max` characters, with a note giving its full length (also when
/// the backend already cut it).
#[must_use]
pub fn shown(text: &Text, max: usize) -> String {
    if text.chars <= max && !text.is_cut() {
        return safe_text(&text.text, max);
    }
    let head: String = text.text.chars().take(max).collect();
    format!("{}... ({} characters in all)", safe_text(&head, max), text.chars)
}

/// A name from Solid Edge in double quotes, made safe; "(name unknown)" when not answered.
#[must_use]
pub fn quoted(text: Option<&Text>) -> String {
    match text {
        Some(t) => format!("\"{}\"", shown(t, MAX_NAME_CHARS)),
        None => "(name unknown)".to_owned(),
    }
}

/// `"Widget.par" (part)`.
#[must_use]
pub fn document_label(document: &DocumentHeader) -> String {
    let kind = document.kind.map_or_else(|| "type unknown".to_owned(), |k| k.label());
    format!("{} ({kind})", quoted_name(document.name.as_deref()))
}

/// An OLE date as ISO text, `2026-01-02T03:04:05` (with `.mmm` when there are milliseconds);
/// `None` outside the years OLE dates allow.
#[must_use]
pub fn iso_date(ole: f64) -> Option<String> {
    let t = OleDate(ole).to_civil()?;
    let mut out = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    );
    if t.millisecond != 0 {
        let _ = write!(out, ".{:03}", t.millisecond);
    }
    Some(out)
}

/// A value in words; with `typed`, followed by its type in brackets where the text alone does
/// not say it.
#[must_use]
pub fn value_text(value: &FieldValue, typed: bool) -> String {
    let (text, kind) = match value {
        FieldValue::Empty => return "empty".to_owned(),
        FieldValue::Unknown => return "unknown".to_owned(),
        FieldValue::Text(t) => (format!("\"{}\"", shown(t, MAX_VALUE_CHARS)), "text"),
        FieldValue::Integer(n) => (n.to_string(), "integer"),
        FieldValue::Number(f) => (f.to_string(), "number"),
        FieldValue::Boolean(b) => (b.to_string(), "boolean"),
        FieldValue::Date(d) => match iso_date(*d) {
            Some(iso) => (iso, "date"),
            None => return format!("(a date out of range, stored as {d})"),
        },
        FieldValue::Exact(s) => (safe_text(s, 64), "exact decimal"),
        FieldValue::Error(code) => return format!("(error code {code:#010X})"),
        FieldValue::Array(n) => return format!("(an array of {n} values, not shown)"),
        FieldValue::Object => return "(an object, not shown)".to_owned(),
        FieldValue::Unsupported(vartype) => return format!("(unsupported type {vartype:#06X})"),
    };
    if typed { format!("{text} ({kind})") } else { text }
}

/// The document `document` names (a name or full path, chosen by [`select`] among the first
/// [`MAX_DOCUMENTS_SEARCHED`] open documents) as its listed position and identity, which the
/// backend checks on the object it reads; or the active one when it is `None`. The inner
/// `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error when the open documents cannot be listed.
pub fn resolve(
    backend: &dyn Backend,
    document: Option<&str>,
) -> Result<Result<DocumentRef, String>, BackendError> {
    let Some(name) = document else {
        return Ok(Ok(DocumentRef::Active));
    };
    let options = ListOptions { offset: 0, limit: MAX_DOCUMENTS_SEARCHED, with_paths: true };
    let list = backend.documents(options)?;
    let chosen = select(&list, name)
        .map_err(|text| text.replace("with `name` set to", "with `document` set to"));
    Ok(chosen.and_then(|doc| {
        // `select` returns a reference into `list.items`, whose positions start at the offset.
        let at = list.items.iter().position(|d| std::ptr::eq(d, doc)).unwrap_or(usize::MAX);
        document_ref(doc, list.offset.saturating_add(at))
    }))
}

/// How the backend checks it reads `doc`, listed at 0-based `index`: by its full path, or for
/// a document never saved by its name ([`select`] proved it unique in the list).
fn document_ref(doc: &DocumentInfo, index: usize) -> Result<DocumentRef, String> {
    let at = DocumentRef::At { index, name: doc.name.clone(), full_path: doc.full_path.clone() };
    match (doc.full_path.as_deref(), doc.name.as_deref()) {
        (Some(path), name) if !path.is_empty() || name.is_some() => Ok(at),
        _ => Err(format!(
            "Solid Edge did not give the full path of {}, so it cannot be found again to be \
             read. Try again, or make it the active document and leave `document` out.",
            quoted_name(doc.name.as_deref())
        )),
    }
}

/// The text of the error result for a read that did not reach the data: no active document,
/// or a document of the wrong kind (`works_on` names the kinds that work).
pub(crate) fn not_read<T>(read: &DocumentRead<T>, tool: &str, works_on: &str) -> Option<String> {
    match read {
        DocumentRead::Read { .. } => None,
        DocumentRead::NoActiveDocument => Some(
            "No document is active in Solid Edge. Give `document` (se_documents lists the open \
             documents), or open one in Solid Edge."
                .to_owned(),
        ),
        DocumentRead::WrongKind { document } => Some(format!(
            "{} cannot be read by {tool}: it reads {works_on}.",
            document_label(document)
        )),
    }
}

/// `1`, `s`.
pub(crate) fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// "; properties 3 to 7 (offset 2)" for the window of positions `offset..end` when it is not
/// the whole list, else "".
pub(crate) fn range(noun: &str, nouns: &str, offset: usize, end: usize, total: usize) -> String {
    let first = offset.saturating_add(1);
    let last = end;
    if offset == 0 && end == total {
        String::new()
    } else if end.saturating_sub(offset) == 1 {
        format!("; {noun} {first} (offset {offset})")
    } else {
        format!("; {nouns} {first} to {last} (offset {offset})")
    }
}

/// The footer's "More:" line when the rows from position `next` on were not shown; `next`
/// is the position after the last one this answer covers, so the next call neither repeats nor
/// skips a row.
pub(crate) fn more_line(nouns: &str, next: usize, total: usize, cut: bool) -> String {
    if next >= total {
        return String::new();
    }
    format!(
        "More: {nouns} {} to {total} are not shown{}; call again with offset={next}.\n",
        next.saturating_add(1),
        if cut { " (this answer reached its size limit)" } else { "" }
    )
}

/// As many of `rows` (each ending in a newline) as fit in `max_chars` characters with
/// `header(shown)` before and `footer(shown, cut)` after, which always fit; at least one row.
pub(crate) fn fit(
    header: &dyn Fn(usize) -> String,
    rows: &[String],
    footer: &dyn Fn(usize, bool) -> String,
    max_chars: usize,
) -> String {
    let chars = |s: &str| s.chars().count();
    let mut shown = usize::from(!rows.is_empty());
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

/// What se_properties reads, for its wrong-kind error.
const WORKS_ON: &str = "documents of every type except the viewer types and the unspecified type";

/// `se_properties` without `set`: the property sets with their sizes, as many as fit in
/// `max_chars`.
///
/// # Errors
///
/// The text of an error result when nothing was read (no active document, wrong kind).
pub fn property_sets(
    read: &DocumentRead<PropertySetList>,
    max_chars: usize,
) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_properties", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data: list } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let doc = document_label(document);
    let total = list.total;
    if total == 0 {
        return Ok(format!("{doc} has no property sets.\n"));
    }
    let offset = list.offset;
    if list.sets.is_empty() {
        return Ok(format!(
            "{doc} has {total} property set{}; none at offset {offset} (offsets run from 0 to \
             {}).\n",
            plural(total),
            total.saturating_sub(1)
        ));
    }
    let rows: Vec<String> = list
        .sets
        .iter()
        .map(|s| {
            let count = s.count.map_or_else(
                || "size unknown".to_owned(),
                |n| format!("{n} propert{}", if n == 1 { "y" } else { "ies" }),
            );
            format!("- {}: {count}\n", quoted(s.name.as_ref()))
        })
        .collect();
    let header = |shown: usize| {
        format!(
            "Property sets of {doc}: {total}{}\n",
            range("set", "sets", offset, offset.saturating_add(shown), total)
        )
    };
    let footer = |shown: usize, cut: bool| {
        let mut text = more_line("sets", offset.saturating_add(shown), total, cut);
        if list.unreadable > 0 {
            let _ = writeln!(text, "{} of these sets could not be read.", list.unreadable);
        }
        text.push_str("Next: se_properties with `set` lists the properties of one set.\n");
        text
    };
    Ok(fit(&header, &rows, &footer, max_chars))
}

/// `se_properties` with `set`: the set's properties with their values, as many as fit in
/// `max_chars`. `asked` is the set name given.
///
/// # Errors
///
/// The text of an error result when nothing was read or no set has that name.
pub fn properties(
    read: &DocumentRead<SetLookup>,
    asked: &str,
    max_chars: usize,
) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_properties", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let doc = document_label(document);
    match data {
        SetLookup::Missing { names, total } => Err(missing_set(&doc, asked, names, *total)),
        SetLookup::Found(list) => Ok(property_list(&doc, list, max_chars)),
    }
}

fn missing_set(doc: &str, asked: &str, names: &[Option<Text>], total: usize) -> String {
    let asked = safe_text(asked, MAX_NAME_CHARS);
    if total == 0 {
        return format!("No property set is named \"{asked}\": {doc} has no property sets.");
    }
    let listed: Vec<String> =
        names.iter().take(super::MAX_LISTED).map(|n| quoted(n.as_ref())).collect();
    let mut out = format!(
        "No property set of {doc} is named \"{asked}\". Its property sets: {}",
        listed.join(", ")
    );
    let rest = total.saturating_sub(listed.len());
    if rest > 0 {
        let _ = write!(out, " and {rest} more");
    }
    out.push('.');
    if names.len() < total {
        let _ = write!(
            out,
            " Only the first {} of its {total} sets were searched.",
            names.len().min(MAX_SETS_SEARCHED)
        );
    }
    out.push_str(
        " Set names are compared whole, ignoring case; se_properties without `set` lists them.",
    );
    out
}

fn property_list(doc: &str, list: &PropertyList, max_chars: usize) -> String {
    let set = quoted(list.set.as_ref());
    let total = list.total;
    if total == 0 {
        return format!("Property set {set} of {doc} has no properties.\n");
    }
    let offset = list.offset;
    if list.items.is_empty() {
        return format!(
            "Property set {set} of {doc} has {total} propert{}; none at offset {offset} \
             (offsets run from 0 to {}).\n",
            if total == 1 { "y" } else { "ies" },
            total.saturating_sub(1)
        );
    }
    let rows: Vec<String> = list
        .items
        .iter()
        .map(|p| format!("- {} = {}\n", quoted(p.name.as_ref()), value_text(&p.value, true)))
        .collect();
    let dates = list.items.iter().any(|p| matches!(p.value, FieldValue::Date(_)));
    let header = |shown: usize| {
        format!(
            "Property set {set} of {doc}: {total} propert{}{}\n",
            if total == 1 { "y" } else { "ies" },
            range("property", "properties", offset, offset.saturating_add(shown), total)
        )
    };
    let footer = |shown: usize, cut: bool| {
        let mut text = more_line("properties", offset.saturating_add(shown), total, cut);
        if list.unreadable > 0 {
            let _ = writeln!(text, "{} of these properties could not be read.", list.unreadable);
        }
        if dates {
            text.push_str("Dates are the stored local time, with no time zone.\n");
        }
        text
    };
    fit(&header, &rows, &footer, max_chars)
}

/// The property sets of the document `document` names (or the active one), or with `set` the
/// properties of that set, rendered within `max_chars`. The inner `Err` is the text of an error
/// result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    set: Option<&str>,
    page: Page,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    Ok(match set {
        None => property_sets(&backend.property_sets(&target, page)?, max_chars),
        Some(set) => properties(&backend.properties(&target, set, page)?, set, max_chars),
    })
}

#[cfg(test)]
mod tests;
