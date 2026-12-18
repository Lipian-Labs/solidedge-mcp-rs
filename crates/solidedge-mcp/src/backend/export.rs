// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_export` (offered in `engineer` and `full` mode): the formats each
//! kind of document is exported to, the path check, and what the export answers; the file
//! checks afterwards are in [`file_check`].
//!
//! # Formats
//!
//! `Document.SaveCopyAs(path)` picks the format from the extension and leaves the open
//! document's name and `Dirty` alone. Measured on Solid Edge 2026, a part or sheet metal part
//! goes to `stp`, `step`, `x_t`, `igs`, `stl`, `jt`, `pdf` and `dxf`, an assembly to the same
//! but `dxf`, and a draft to `pdf`, `dxf` and `dwg`. Weldments and the other kinds were not
//! measured and are refused. The table is a closed list on purpose:
//!
//! - an assembly to `dxf` or `dwg` shows a dialog and fails;
//! - a pair Solid Edge does not translate does not fail: it silently writes a copy in the
//!   native format under the foreign name (a draft to `stp`, `x_t`, `stl` or `jt`, a sheet
//!   metal part to `dwg`, any model to `png` or `jpg`). So the file is also checked after the
//!   call ([`file_check`]).
//!
//! Pictures are not offered: `se_view` makes them. Times measured: STEP 0.1 to 0.3 s,
//! Parasolid under 0.1 s, PDF about 1 s, IGES about 7 s, close to the default 10 s call
//! timeout.
//!
//! # Dialogs
//!
//! `SaveCopyAs` onto an existing file shows an overwrite dialog and the call never returns,
//! so the new file is checked free before anything is sent and again right before the call.
//! Nothing is written on a network drive. `DisplayAlerts` is never changed.

use std::ffi::OsStr;
use std::fmt;
use std::path::Path;

use super::DocumentKind;
use super::file_path::{check_shape, has_extension};
use super::lifecycle::{MAX_DOCUMENT_PATH_BYTES, local_new_file};
use super::modeling::DocId;

pub use self::file_check::{FileCheck, FileFacts, Signature, check_file};

/// The extensions a part or a sheet metal part is exported to.
pub const MODEL_EXTENSIONS: [&str; 8] = ["stp", "step", "x_t", "igs", "stl", "jt", "pdf", "dxf"];
/// The extensions an assembly is exported to.
pub const ASSEMBLY_EXTENSIONS: [&str; 7] = ["stp", "step", "x_t", "igs", "stl", "jt", "pdf"];
/// The extensions a draft is exported to.
pub const DRAFT_EXTENSIONS: [&str; 3] = ["pdf", "dxf", "dwg"];
/// Picture extensions, refused with a pointer to `se_view`.
const PICTURE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff"];
/// The example of a good `path`.
const EXPORT_EXAMPLE: &str = r"C:\Work\bracket.stp";

/// A format `se_export` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportFormat {
    /// STEP (`stp`, `step`).
    Step,
    /// Parasolid text (`x_t`).
    Parasolid,
    /// IGES (`igs`).
    Iges,
    /// STL (`stl`).
    Stl,
    /// JT (`jt`).
    Jt,
    /// PDF (`pdf`).
    Pdf,
    /// DXF (`dxf`).
    Dxf,
    /// DWG (`dwg`).
    Dwg,
}

/// Every extension `se_export` knows, with its format.
const FORMATS: [(&str, ExportFormat); 9] = [
    ("stp", ExportFormat::Step),
    ("step", ExportFormat::Step),
    ("x_t", ExportFormat::Parasolid),
    ("igs", ExportFormat::Iges),
    ("stl", ExportFormat::Stl),
    ("jt", ExportFormat::Jt),
    ("pdf", ExportFormat::Pdf),
    ("dxf", ExportFormat::Dxf),
    ("dwg", ExportFormat::Dwg),
];

impl ExportFormat {
    /// The format of an extension (ASCII case ignored), `None` for one not in the table.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        FORMATS.iter().find(|(e, _)| e.eq_ignore_ascii_case(extension)).map(|(_, f)| *f)
    }

    /// The format in words.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Step => "STEP",
            Self::Parasolid => "Parasolid text",
            Self::Iges => "IGES",
            Self::Stl => "STL",
            Self::Jt => "JT",
            Self::Pdf => "PDF",
            Self::Dxf => "DXF",
            Self::Dwg => "DWG",
        }
    }

    /// Whether an export takes long: IGES, about 7 s, close to the default 10 s call timeout.
    #[must_use]
    pub fn is_slow(self) -> bool {
        matches!(self, Self::Iges)
    }

    /// The sentence about the time an export takes, for a slow format ([`Self::is_slow`]).
    #[must_use]
    pub fn slow_note(self) -> Option<&'static str> {
        self.is_slow().then_some(
            "IGES takes about 7 s in Solid Edge, close to the default call timeout of 10 s; raise \
             SE_MCP_TIMEOUT_MS if it times out.",
        )
    }
}

/// The extensions a document of `kind` is exported to, `None` for a kind not measured.
#[must_use]
pub fn export_extensions(kind: DocumentKind) -> Option<&'static [&'static str]> {
    match kind {
        DocumentKind::Part
        | DocumentKind::SynchronousPart
        | DocumentKind::SheetMetal
        | DocumentKind::SynchronousSheetMetal => Some(&MODEL_EXTENSIONS),
        DocumentKind::Assembly | DocumentKind::SynchronousAssembly => Some(&ASSEMBLY_EXTENSIONS),
        DocumentKind::Draft => Some(&DRAFT_EXTENSIONS),
        _ => None,
    }
}

/// What `se_export` writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSpec {
    /// A registered document.
    pub document: DocId,
    /// The new file, checked by [`check_export_path`], its folder in canonical form.
    pub path: String,
    /// The format of its extension.
    pub format: ExportFormat,
}

/// `se_export`'s new file for a document of `kind`: the shape rules of `se_save`'s `as`, an
/// extension of the kind's row of the table, a local folder that exists, and no file there
/// yet. Answers the path (its folder in canonical form) and the format.
///
/// # Errors
///
/// A sentence naming what is wrong; the path is quoted only through the caller.
pub fn check_export_path(text: &str, kind: DocumentKind) -> Result<(String, ExportFormat), String> {
    if text.len() > MAX_DOCUMENT_PATH_BYTES {
        return Err(format!("`path` is longer than {MAX_DOCUMENT_PATH_BYTES} bytes; shorten it."));
    }
    let Some(allowed) = export_extensions(kind) else {
        return Err(format!(
            "This {} document is not exported: its formats were not measured. se_export takes \
             part, sheet metal, assembly and draft documents.",
            kind.label()
        ));
    };
    let path = Path::new(text.trim());
    check_shape(path, "path", EXPORT_EXAMPLE)?;
    let format = path
        .extension()
        .and_then(OsStr::to_str)
        .filter(|_| has_extension(path, allowed))
        .and_then(ExportFormat::from_extension)
        .ok_or_else(|| extension_sentence(path, kind, allowed))?;
    Ok((local_new_file(path, "path")?, format))
}

/// The refusal of an extension the kind is not exported to, listing what it takes.
fn extension_sentence(path: &Path, kind: DocumentKind, allowed: &[&str]) -> String {
    let mut out = format!(
        "This {} document is exported only to {}; Solid Edge writes other formats as a copy in \
         its own format under the foreign name, or shows a dialog.",
        kind.label(),
        listed(allowed)
    );
    if has_extension(path, &PICTURE_EXTENSIONS) {
        out.push_str(" For a picture, use se_view.");
    }
    out
}

/// `.a, .b or .c`.
fn listed(extensions: &[&str]) -> String {
    let dotted = |e: &&str| format!(".{e}");
    match extensions.split_last() {
        Some((last, [])) => dotted(last),
        Some((last, rest)) => {
            let rest: Vec<String> = rest.iter().map(dotted).collect();
            format!("{} or {}", rest.join(", "), dotted(last))
        }
        None => String::new(),
    }
}

/// The document's name and state, read before and after the export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocState {
    /// `FullName` (`Some("")`: never saved), `None` when not answered.
    pub full_path: Option<String>,
    /// `Dirty`, `None` when not answered.
    pub dirty: Option<bool>,
}

/// A document `se_export` wrote a copy of, with the checks afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    /// Its id.
    pub document: DocId,
    /// The format written.
    pub format: ExportFormat,
    /// The new file.
    pub path: String,
    /// The document before the call.
    pub before: DocState,
    /// And after.
    pub after: DocState,
    /// What the file holds.
    pub file: FileCheck,
}

impl Exported {
    /// Whether the document's full path and `Dirty` were read both times and did not change.
    #[must_use]
    pub fn document_unchanged(&self) -> bool {
        let answered = self.before.full_path.is_some() && self.before.dirty.is_some();
        answered && self.before == self.after
    }

    /// Whether every check after the export passed: the file, and the document unchanged.
    #[must_use]
    pub fn verified(&self) -> bool {
        self.file.passed() && self.document_unchanged()
    }
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.words())
    }
}

pub mod file_check;

#[cfg(test)]
mod tests;
