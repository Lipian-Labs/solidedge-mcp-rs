// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_export`: arguments, checks and text (offered in `engineer` and `full` mode). Everything
//! here runs without Solid Edge: the server checks the arguments with [`prepare_export`] (on
//! the blocking pool, since it looks at files; a dry run stops after it), asks the backend, and
//! turns its answer into text with [`export_answer`]. A refusal, or a check after the call that
//! did not pass, is the text of an error result; a file that did not pass is left on disk.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::lifecycle::{quoted, refused_path, registered_id};
use super::modeling::dry_run_text;
use crate::backend::DocumentKind;
use crate::backend::export::file_check::StartRule;
use crate::backend::export::{
    ExportFormat, ExportSpec, Exported, FileCheck, FileFacts, Signature, check_export_path,
};
use crate::backend::lifecycle::Outcome;
use crate::backend::modeling::Registered;

/// Input of `se_export`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ExportArgs {
    /// The document id se_part_new or se_open returned, e.g. "doc-1".
    #[schemars(length(max = 32))]
    pub document: String,
    /// The new file: an absolute path in a local folder that exists, to a file that does not
    /// exist yet (nothing is ever overwritten). Its extension picks the format: .stp, .step,
    /// .x_t, .igs, .stl, .jt, .pdf or .dxf for a part or sheet metal part; the same but .dxf
    /// for an assembly; .pdf, .dxf or .dwg for a draft.
    #[schemars(length(max = 1024))]
    pub path: String,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// `se_export`'s checks: a registered document, and a new file with an extension its kind is
/// exported to (see [`check_export_path`]).
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_export(args: &ExportArgs, registered: &Registered) -> Result<ExportSpec, String> {
    let document = registered_id(&args.document, registered)?;
    let kind = registered.kind(document).unwrap_or(DocumentKind::Part);
    let (path, format) =
        check_export_path(&args.path, kind).map_err(|e| refused_path(&e, "path", &args.path))?;
    Ok(ExportSpec { document, path, format })
}

/// The text of a dry run of `se_export`.
#[must_use]
pub fn export_dry_run(spec: &ExportSpec) -> String {
    let (id, format, path) = (spec.document, spec.format, quoted(&spec.path));
    let mut what = format!("{id} would be exported as {format} to the new file {path}.");
    if let Some(note) = spec.format.slow_note() {
        what.push(' ');
        what.push_str(note);
    }
    dry_run_text(&what)
}

/// `se_export`'s answer: the text with each check after the export; an error result when one
/// did not pass, or the refusal's.
///
/// # Errors
///
/// The refusal's sentence, or the text when a check after the export did not pass.
pub fn export_answer(outcome: Outcome<Exported>) -> Result<String, String> {
    let done = outcome.map_err(|refusal| refusal.to_string())?;
    let (id, format, path) = (done.document, done.format, quoted(&done.path));
    let mut out = format!(
        "Exported {id} as {format} to {path}. The open document keeps its name; the file is a \
         copy.\n"
    );
    out.push_str("Checks after exporting:\n");
    file_lines(&mut out, format, &done.file);
    document_lines(&mut out, &done);
    if let Some(note) = format.slow_note() {
        let _ = writeln!(out, "{note}");
    }
    if done.verified() {
        return Ok(out);
    }
    if done.file == FileCheck::Missing {
        out.push_str("Not every check passed: no file was written; look at se_documents.\n");
    } else {
        let _ = writeln!(
            out,
            "Not every check passed. The file {path} was left on disk (this server never \
             deletes files); look at it and at se_documents before relying on either."
        );
    }
    Err(out)
}

/// One line per check of the file.
fn file_lines(out: &mut String, format: ExportFormat, file: &FileCheck) {
    let facts = match file {
        FileCheck::Missing => {
            out.push_str("- file: NOT FOUND on disk\n");
            return;
        }
        FileCheck::Unreadable(why) => {
            let _ = writeln!(out, "- file: COULD NOT BE READ ({why})");
            return;
        }
        FileCheck::Read(facts) => facts,
    };
    let FileFacts { bytes, native, signature } = *facts;
    if bytes == 0 {
        out.push_str("- file: EMPTY on disk\n");
    } else {
        let _ = writeln!(out, "- file: {bytes} bytes on disk");
    }
    let _ = writeln!(out, "- format signature: {}", signature_words(format, signature));
    if native {
        let _ = writeln!(
            out,
            "- native copy: YES; the file starts as a Solid Edge document does, so Solid Edge \
             wrote a copy in its own format under the {format} name"
        );
    } else {
        out.push_str("- native copy: no\n");
    }
}

/// The signature check in words.
fn signature_words(format: ExportFormat, signature: Signature) -> String {
    let start = StartRule::of(format).words().unwrap_or_default();
    match signature {
        Signature::Found => format!("found ({start})"),
        Signature::Missing => format!("MISSING (a {format} file starts with {start})"),
        Signature::NoneKnown => format!("none is fixed for {format}; not checked"),
    }
}

/// A full path as the text shows it.
fn shown(full: &str) -> String {
    if full.is_empty() { "never saved".to_owned() } else { quoted(full) }
}

/// One line each for the document's full path and `Dirty`, before against after.
fn document_lines(out: &mut String, done: &Exported) {
    let (before, after) = (&done.before, &done.after);
    let full = match (before.full_path.as_deref(), after.full_path.as_deref()) {
        (Some(b), Some(a)) if b == a => format!("unchanged ({})", shown(b)),
        (Some(b), Some(a)) => format!("CHANGED from {} to {}", shown(b), shown(a)),
        _ => "unknown (FullName was not answered)".to_owned(),
    };
    let _ = writeln!(out, "- document full path: {full}");
    let dirty = match (before.dirty, after.dirty) {
        (Some(b), Some(a)) if b == a => format!("unchanged (Dirty is {b})"),
        (Some(b), Some(a)) => format!("CHANGED (Dirty was {b}, now {a})"),
        _ => "unknown (Dirty was not answered)".to_owned(),
    };
    let _ = writeln!(out, "- unsaved changes flag: {dirty}");
}

#[cfg(test)]
mod tests;
