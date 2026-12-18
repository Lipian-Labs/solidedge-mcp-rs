// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_open`, `se_save` and `se_close`: arguments, checks and text (offered in `engineer` and
//! `full` mode). Everything here runs without Solid Edge: the server checks the arguments with
//! the `prepare_*` functions (on the blocking pool, since they look at files; a dry run of
//! `se_save` stops after them), asks the backend, and turns its answer into text with the
//! `*_answer` functions. A refusal, or a check after the call that did not pass, is the text of
//! an error result. `se_export` (`live::export`) shares the id and path helpers.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::dry_run_text;
use super::{MAX_NAME_CHARS, MAX_PATH_CHARS, safe_text};
use crate::alerts::AlertsArg;
use crate::backend::DocumentKind;
use crate::backend::lifecycle::{
    CloseSpec, Closed, OpenSpec, Opened, Outcome, SaveSpec, Saved, check_open_path,
    check_save_as_path,
};
use crate::backend::modeling::{DocId, Registered};

/// The longest `document` read, in bytes.
const MAX_DOCUMENT_BYTES: usize = 64;
/// The most characters of a refused `document` shown back.
const MAX_ID_SHOWN: usize = 40;

/// Input of `se_open`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct OpenArgs {
    /// The absolute path of a Solid Edge file on a drive letter, ending in .par, .psm, .asm,
    /// .dft or .pwd. The file must exist and must not be open in Solid Edge already (unless
    /// this session opened it).
    #[schemars(length(max = 1024))]
    pub path: String,
    /// "off" turns Solid Edge's question dialogs off for this call only, so opening a
    /// sub-assembly does not ask whether to open its parent; they are turned back on when the
    /// call ends, whatever happens. "on" (the default) leaves them on.
    pub alerts: Option<AlertsArg>,
}

/// Input of `se_save`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SaveArgs {
    /// The document id se_part_new or se_open returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// Save as this new file instead: an absolute path with the extension of the document's
    /// kind (.par, .psm, .asm, .dft or .pwd), in a local folder that exists, to a file that
    /// does not exist yet (nothing is ever overwritten). The open document is then named by
    /// the new file.
    #[serde(rename = "as")]
    #[schemars(length(max = 1024))]
    pub save_as: Option<String>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// Input of `se_close`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CloseArgs {
    /// The document id se_part_new or se_open returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// Close it also when it has changes that are not saved; they are lost (default false).
    pub discard: Option<bool>,
}

/// A path the checks refused, with the path and what was not done.
pub(super) fn refused_path(reason: &str, field: &str, text: &str) -> String {
    format!(
        "{reason} (`{field}` was \"{}\"; nothing was sent.)",
        safe_text(text.trim(), MAX_PATH_CHARS)
    )
}

/// `se_open`'s checks: see [`check_open_path`].
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_open(args: &OpenArgs) -> Result<OpenSpec, String> {
    check_open_path(&args.path).map_err(|e| refused_path(&e, "path", &args.path))
}

/// A registered document id of any kind, or the error text.
pub(super) fn registered_id(text: &str, registered: &Registered) -> Result<DocId, String> {
    // Before any trimming, so padding does not get past the cap.
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(format!("`document` is longer than {MAX_DOCUMENT_BYTES} bytes."));
    }
    let Some(id) = DocId::parse(text) else {
        return Err(format!(
            "`document` is \"{}\"; give an id se_part_new or se_open returned, like doc-1.",
            safe_text(text, MAX_ID_SHOWN)
        ));
    };
    if !registered.has_document(id) {
        let known: Vec<String> = registered.documents.iter().map(ToString::to_string).collect();
        let known = if known.is_empty() { "none".to_owned() } else { known.join(", ") };
        return Err(format!(
            "No document {id} is registered in this session (known: {known}). se_save, \
             se_close and se_export work only on documents se_part_new created or se_open opened."
        ));
    }
    Ok(id)
}

/// `se_save`'s checks: a registered document, and the new file of `as` when given (a new
/// file with the extension of the document's kind).
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_save(args: &SaveArgs, registered: &Registered) -> Result<SaveSpec, String> {
    let document = registered_id(&args.document, registered)?;
    let target = match args.save_as.as_deref().filter(|t| !t.trim().is_empty()) {
        Some(text) => {
            let kind = registered.kind(document).unwrap_or(DocumentKind::Part);
            Some(check_save_as_path(text, kind).map_err(|e| refused_path(&e, "as", text))?)
        }
        None => None,
    };
    Ok(SaveSpec { document, target })
}

/// `se_close`'s checks: a registered document.
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_close(args: &CloseArgs, registered: &Registered) -> Result<CloseSpec, String> {
    let document = registered_id(&args.document, registered)?;
    Ok(CloseSpec { document, discard: args.discard == Some(true) })
}

/// A path in double quotes, made safe.
pub(super) fn quoted(path: &str) -> String {
    format!("\"{}\"", safe_text(path, MAX_PATH_CHARS))
}

/// `yes`, `no` or `unknown`.
fn yes_no(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

/// `se_open`'s answer: the text, or the refusal as the text of an error result.
///
/// # Errors
///
/// The refusal's sentence.
pub fn open_answer(outcome: Outcome<Opened>) -> Result<String, String> {
    let done = outcome.map_err(|refusal| refusal.to_string())?;
    let path = quoted(&done.full_path);
    let mut out = if done.already {
        format!(
            "{path} is already open as {}: this session opened it before, so it was not \
             opened again.\n",
            done.id
        )
    } else {
        format!("Opened {path} as {}.\n", done.id)
    };
    let _ = writeln!(out, "Kind: {}. Read-only: {}.", done.kind.label(), yes_no(done.read_only));
    if done.read_only == Some(true) {
        out.push_str("It is read-only: se_save takes it only with `as` and a new file.\n");
    }
    Ok(out)
}

/// The text of a dry run of `se_save`.
#[must_use]
pub fn save_dry_run(spec: &SaveSpec) -> String {
    let what = match &spec.target {
        Some(target) => {
            format!("{} would be saved as the new file {}.", spec.document, quoted(target))
        }
        None => format!("{} would be saved to its own file.", spec.document),
    };
    dry_run_text(&what)
}

/// `se_save`'s answer: the text with each check after saving; an error result when one did
/// not pass, or the refusal's.
///
/// # Errors
///
/// The refusal's sentence, or the text when a check after saving did not pass.
pub fn save_answer(outcome: Outcome<Saved>) -> Result<String, String> {
    let done = outcome.map_err(|refusal| refusal.to_string())?;
    let expected = quoted(&done.expected);
    let mut out = if done.saved_as {
        format!(
            "Saved {} as {expected}. The open document is now named by the new file; the old \
             file, if any, was left as it was.\n",
            done.document
        )
    } else {
        format!("Saved {} to {expected}.\n", done.document)
    };
    check_lines(&mut out, &done);
    if done.verified() {
        return Ok(out);
    }
    out.push_str(
        "Not every check passed; look at se_documents and the file before relying on it.\n",
    );
    Err(out)
}

/// One line per check after saving.
fn check_lines(out: &mut String, done: &Saved) {
    out.push_str("Checks after saving:\n");
    let dirty = match done.dirty {
        Some(false) => "none (Dirty is false)",
        Some(true) => "STILL THERE (Dirty is true)",
        None => "unknown (Dirty was not answered)",
    };
    let _ = writeln!(out, "- unsaved changes: {dirty}");
    let full = match (&done.full_path, done.path_matches()) {
        (Some(full), true) => format!("{}, as expected", quoted(full)),
        (Some(full), false) => format!("{}, NOT the expected file", quoted(full)),
        (None, _) => "unknown (FullName was not answered)".to_owned(),
    };
    let _ = writeln!(out, "- full path: {full}");
    let file = match done.file_bytes {
        Some(0) => "EMPTY on disk".to_owned(),
        Some(bytes) => format!("{bytes} bytes on disk"),
        None => "NOT FOUND on disk".to_owned(),
    };
    let _ = writeln!(out, "- file: {file}");
}

/// The document as the close text names it: its path, or its name when it was never saved.
fn closed_label(done: &Closed) -> String {
    match (done.full_path.as_deref(), done.name.as_deref()) {
        (Some(path), _) if !path.is_empty() => quoted(path),
        (_, Some(name)) => format!("\"{}\"", safe_text(name, MAX_NAME_CHARS)),
        _ => "(name unknown)".to_owned(),
    }
}

/// `se_close`'s answer: the text; an error result when the document count did not go down by
/// one, or the refusal's.
///
/// # Errors
///
/// The refusal's sentence, or the text when the count did not go down by one.
pub fn close_answer(outcome: Outcome<Closed>) -> Result<String, String> {
    let done = outcome.map_err(|refusal| refusal.to_string())?;
    let changes = match done.had_changes {
        Some(false) => "it had no unsaved changes",
        Some(true) => "its unsaved changes were discarded",
        None => "whether it had unsaved changes is unknown; any were discarded",
    };
    let mut out =
        format!("Closed {} ({}) without saving; {changes}.\n", done.document, closed_label(&done));
    let count = |n: Option<usize>| n.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
    let (before, after) = (count(done.count_before), count(done.count_after));
    let _ = write!(out, "Open documents: {before} before, {after} after");
    let dropped = done.count_dropped();
    out.push_str(if dropped { ".\n" } else { ": NOT one less; look at se_documents.\n" });
    let _ = writeln!(
        out,
        "{} and its sketches are no longer registered; the id is not used again.",
        done.document
    );
    if dropped { Ok(out) } else { Err(out) }
}

#[cfg(test)]
mod tests;
