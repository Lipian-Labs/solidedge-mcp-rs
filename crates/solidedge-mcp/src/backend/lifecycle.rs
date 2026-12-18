// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_open`, `se_save` and `se_close` (offered in `engineer` and `full`
//! mode) and their refusals; the path checks are in [`paths`].
//!
//! # Which documents
//!
//! The three tools work only on documents this session holds: `se_open` registers the
//! document it opens in the registry `se_part_new` uses (`doc-1`, ...), and `se_save` and
//! `se_close` name a document by that id. A file that is already open in Solid Edge and not
//! registered is never taken over: `Documents.Open` would hand back the user's own document,
//! and a later `se_close` would close it.
//!
//! # Dialogs
//!
//! Every case that makes Solid Edge show a modal dialog (and the call never return) is refused
//! before anything is sent. Measured on Solid Edge 2026: `Documents.Open` on a missing file
//! shows "Document Error" and on another kind of file "No translator is available"; `Save` on a
//! document never saved opens the Save As dialog and on a read-only one shows "Cannot save the
//! file"; `SaveAs` onto an existing file asks to overwrite it; `Close()` on a changed document
//! asks to save it, `Close(False)` never asks. `DisplayAlerts` is never changed: with it false
//! Solid Edge overwrites silently.

use std::fmt;

use super::DocumentKind;
use super::modeling::{DocId, MAX_DOCUMENTS};

pub use self::paths::{
    check_open_path, check_save_as_path, file_size, kind_from_extension, local_new_file,
    own_file_on_network, still_free, still_free_for_export,
};

/// The extensions `se_open` takes: part, sheet metal, assembly, draft, weldment.
pub const OPEN_EXTENSIONS: [&str; 5] = ["par", "psm", "asm", "dft", "pwd"];
/// The longest path `se_open` and `se_save` take, in bytes.
pub const MAX_DOCUMENT_PATH_BYTES: usize = 1024;
/// The most open documents `se_open` reads to tell whether its file is open already; with
/// more open, it refuses.
pub const MAX_DOCUMENTS_SCANNED: usize = 1000;

/// The extension of a document of `kind`, `None` for a kind this server does not save as a
/// new file (viewers, unknown kinds).
#[must_use]
pub fn kind_extension(kind: DocumentKind) -> Option<&'static str> {
    match kind {
        DocumentKind::Part | DocumentKind::SynchronousPart => Some("par"),
        DocumentKind::SheetMetal | DocumentKind::SynchronousSheetMetal => Some("psm"),
        DocumentKind::Assembly
        | DocumentKind::SynchronousAssembly
        | DocumentKind::WeldmentAssembly => Some("asm"),
        DocumentKind::Draft => Some("dft"),
        DocumentKind::Weldment => Some("pwd"),
        _ => None,
    }
}

/// What `se_open` opens, checked by [`check_open_path`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSpec {
    /// The canonical path, on a drive letter; this is what `Documents.Open` gets.
    pub path: String,
    /// The path as given (trimmed), also compared with the open documents' paths.
    pub given: String,
}

/// What `se_save` saves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSpec {
    /// A registered document.
    pub document: DocId,
    /// The new file for `SaveAs`, checked by [`check_save_as_path`]; `None` saves the
    /// document to its own file.
    pub target: Option<String>,
}

/// What `se_close` closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseSpec {
    /// A registered document.
    pub document: DocId,
    /// Close it also when it has changes that are not saved; they are lost.
    pub discard: bool,
}

/// Why a document tool sent nothing that changes anything. Every variant is a sentence
/// ([`fmt::Display`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentRefusal {
    /// `se_open`: a document with the path is open in Solid Edge and this session did not
    /// register it.
    OpenElsewhere,
    /// `se_open`: not every open document's path could be read.
    PartialList {
        /// How many documents are open.
        total: usize,
        /// How many of them had their path read.
        read: usize,
    },
    /// `se_open`: the registry holds [`MAX_DOCUMENTS`] documents.
    RegistryFull,
    /// `se_save`: Solid Edge did not say where the document is saved.
    PathUnknown,
    /// `se_save`: the document was never saved.
    NeverSaved,
    /// `se_save`: the document is read-only (`known`), or Solid Edge did not say.
    ReadOnly {
        /// Whether `ReadOnly` answered true (else it did not answer).
        known: bool,
    },
    /// `se_save`: the document's own file is on a network drive.
    OnNetwork,
    /// `se_save`: the new file is no longer free right before `SaveAs`; the sentence why.
    TargetTaken(String),
    /// `se_export`: the new file is no longer free right before `SaveCopyAs`; the sentence why.
    ExportTargetTaken(String),
    /// `se_close`: the document has unsaved changes (`known`), or Solid Edge did not say.
    Unsaved {
        /// Whether `Dirty` answered true (else it did not answer).
        known: bool,
    },
}

impl fmt::Display for DocumentRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenElsewhere => f.write_str(
                "The file is already open in Solid Edge; this server only handles documents it \
                 opened itself, so it was not opened again or registered.",
            ),
            Self::PartialList { total, read } => write!(
                f,
                "The paths of the open documents could not all be read ({read} of {total}), so \
                 whether the file is open already cannot be told; it was not opened."
            ),
            Self::RegistryFull => write!(
                f,
                "This session already holds {MAX_DOCUMENTS} documents it created or opened; \
                 close one with se_close first."
            ),
            Self::PathUnknown => f.write_str(
                "Solid Edge did not say where the document is saved, so it was not saved; give \
                 `as` with a new file name.",
            ),
            Self::NeverSaved => f.write_str(
                "The document was never saved, so it has no file yet (Solid Edge would show its \
                 Save As dialog); give `as` with a new file name.",
            ),
            Self::ReadOnly { known: true } => f.write_str(
                "The document is read-only (Solid Edge would show \"Cannot save the file\"); \
                 give `as` with a new file name.",
            ),
            Self::ReadOnly { known: false } => f.write_str(
                "Solid Edge did not say whether the document is read-only, so it was not saved; \
                 give `as` with a new file name.",
            ),
            Self::OnNetwork => f.write_str(
                "The document's file is on a network drive; this server does not write there. \
                 Give `as` with a new file in a local folder.",
            ),
            Self::TargetTaken(cause) => write!(f, "Nothing was saved. {cause}"),
            Self::ExportTargetTaken(cause) => write!(f, "Nothing was exported. {cause}"),
            Self::Unsaved { known: true } => f.write_str(
                "The document has changes that are not saved; save them with se_save first, or \
                 pass `discard: true` to close it without them.",
            ),
            Self::Unsaved { known: false } => f.write_str(
                "Solid Edge did not say whether the document has unsaved changes; save it with \
                 se_save first, or pass `discard: true` to close it without saving.",
            ),
        }
    }
}

/// A document tool's answer: done, or refused before anything was changed.
pub type Outcome<T> = Result<T, DocumentRefusal>;

/// A document `se_open` opened, or found this session had opened already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// Its id in the registry.
    pub id: DocId,
    /// Its kind (Solid Edge's answer, else the file's extension).
    pub kind: DocumentKind,
    /// Whether it is read-only, `None` when Solid Edge did not say.
    pub read_only: Option<bool>,
    /// Its full path as Solid Edge reports it.
    pub full_path: String,
    /// Whether this session had registered it before (nothing was opened).
    pub already: bool,
}

/// A document `se_save` saved, re-read afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// Its id.
    pub document: DocId,
    /// Whether it was saved as a new file (`SaveAs`), else to its own (`Save`).
    pub saved_as: bool,
    /// The file it should now be saved in.
    pub expected: String,
    /// `Dirty` afterwards, `None` when not answered.
    pub dirty: Option<bool>,
    /// `FullName` afterwards, `None` when not answered.
    pub full_path: Option<String>,
    /// The size of the expected file afterwards, `None` when it is not there.
    pub file_bytes: Option<u64>,
}

impl Saved {
    /// Whether `FullName` afterwards is the expected file.
    #[must_use]
    pub fn path_matches(&self) -> bool {
        self.full_path.as_deref().is_some_and(|p| crate::live::same_file_name(p, &self.expected))
    }

    /// Whether every check after saving passed: no unsaved changes, the expected path, and a
    /// file there that is not empty.
    #[must_use]
    pub fn verified(&self) -> bool {
        self.dirty == Some(false) && self.path_matches() && self.file_bytes.is_some_and(|n| n > 0)
    }
}

/// A document `se_close` closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    /// Its id, no longer registered.
    pub document: DocId,
    /// Its name, read before closing.
    pub name: Option<String>,
    /// Its full path read before closing (`Some("")`: never saved).
    pub full_path: Option<String>,
    /// Whether it had changes that were not saved (they are lost), `None` when not answered.
    pub had_changes: Option<bool>,
    /// How many documents were open before.
    pub count_before: Option<usize>,
    /// And after.
    pub count_after: Option<usize>,
}

impl Closed {
    /// Whether the document count went down by exactly one.
    #[must_use]
    pub fn count_dropped(&self) -> bool {
        matches!(
            (self.count_before, self.count_after),
            (Some(before), Some(after)) if after.checked_add(1) == Some(before)
        )
    }
}

pub mod paths;

#[cfg(test)]
mod tests;
