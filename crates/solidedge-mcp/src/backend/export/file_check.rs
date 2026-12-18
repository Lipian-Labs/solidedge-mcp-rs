// SPDX-License-Identifier: MIT OR Apache-2.0
//! The check of a file `se_export` wrote: it exists, is not empty, is not a copy in Solid
//! Edge's native format, and starts with its format's own signature where one was measured.
//!
//! Solid Edge does not fail on a pair it does not translate: it writes a copy in its native
//! format under the foreign name (measured on Solid Edge 2026). A native document is an OLE
//! compound file, so it starts with [`NATIVE_SIGNATURE`]. The signatures measured: STEP
//! `ISO-10303-21`, Parasolid text `**ABCDEFGHIJ`, PDF `%PDF-`, JT `Version `, DXF (after
//! optional blanks) `0`, a line break and `SECTION`, DWG `AC10`. IGES and STL have no fixed
//! start, so only the other checks apply to them. Only the first [`HEADER_BYTES`] bytes are
//! read; the file is never changed or deleted.

use std::fs::{self, File};
use std::io::{ErrorKind as IoKind, Read};
use std::path::Path;

use super::ExportFormat;

/// The first bytes of an OLE compound file, which every native Solid Edge document is.
pub const NATIVE_SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
/// How many bytes of the file are read.
pub const HEADER_BYTES: u64 = 64;
/// The start of a STEP file.
const STEP_SIGNATURE: &[u8] = b"ISO-10303-21";
/// The start of a Parasolid text file.
const PARASOLID_SIGNATURE: &[u8] = b"**ABCDEFGHIJ";
/// The start of a PDF file.
const PDF_SIGNATURE: &[u8] = b"%PDF-";
/// The start of a JT file.
const JT_SIGNATURE: &[u8] = b"Version ";
/// The start of a DWG file (the version follows).
const DWG_SIGNATURE: &[u8] = b"AC10";
/// The group code that opens a DXF file.
const DXF_GROUP_CODE: &[u8] = b"0";
/// The name that follows it on the next line.
const DXF_SECTION: &[u8] = b"SECTION";

/// How a format's file starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRule {
    /// With these bytes.
    Prefix(&'static [u8]),
    /// As a DXF file: optional blanks, `0`, a line break, `SECTION`.
    Dxf,
    /// No fixed start was measured.
    Free,
}

impl StartRule {
    /// The rule for `format`.
    #[must_use]
    pub fn of(format: ExportFormat) -> Self {
        match format {
            ExportFormat::Step => Self::Prefix(STEP_SIGNATURE),
            ExportFormat::Parasolid => Self::Prefix(PARASOLID_SIGNATURE),
            ExportFormat::Pdf => Self::Prefix(PDF_SIGNATURE),
            ExportFormat::Jt => Self::Prefix(JT_SIGNATURE),
            ExportFormat::Dwg => Self::Prefix(DWG_SIGNATURE),
            ExportFormat::Dxf => Self::Dxf,
            ExportFormat::Iges | ExportFormat::Stl => Self::Free,
        }
    }

    /// The signature in words, `None` for [`StartRule::Free`].
    #[must_use]
    pub fn words(self) -> Option<String> {
        match self {
            Self::Prefix(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            Self::Dxf => Some("0 and SECTION on the next line".to_owned()),
            Self::Free => None,
        }
    }

    /// How `head`, the first bytes of a file, fits the rule.
    #[must_use]
    pub fn judge(self, head: &[u8]) -> Signature {
        let found = match self {
            Self::Prefix(bytes) => head.starts_with(bytes),
            Self::Dxf => dxf_start(head),
            Self::Free => return Signature::NoneKnown,
        };
        if found { Signature::Found } else { Signature::Missing }
    }
}

/// Whether `head` starts as a DXF file does.
fn dxf_start(head: &[u8]) -> bool {
    let blanks = head.iter().take_while(|b| **b == b' ').count();
    let rest = head.get(blanks..).unwrap_or_default();
    let Some(rest) = rest.strip_prefix(DXF_GROUP_CODE) else {
        return false;
    };
    let next = rest.strip_prefix(b"\r\n").or_else(|| rest.strip_prefix(b"\n"));
    next.is_some_and(|line| line.starts_with(DXF_SECTION))
}

/// Whether a file starts with its format's signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    /// It does.
    Found,
    /// It does not.
    Missing,
    /// The format has no fixed start (IGES, STL).
    NoneKnown,
}

/// What was found in a file that was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileFacts {
    /// Its size in bytes.
    pub bytes: u64,
    /// Whether it starts with [`NATIVE_SIGNATURE`].
    pub native: bool,
    /// Whether it starts with its format's signature.
    pub signature: Signature,
}

/// The file at the export's path, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileCheck {
    /// No file is there.
    Missing,
    /// Something is there that could not be read as a file; why.
    Unreadable(String),
    /// The file was read.
    Read(FileFacts),
}

impl FileCheck {
    /// Whether the file passed: not empty, not native, and its signature where one is known.
    #[must_use]
    pub fn passed(&self) -> bool {
        matches!(
            self,
            Self::Read(f) if f.bytes > 0 && !f.native && f.signature != Signature::Missing
        )
    }
}

/// Check the file at `path` for `format`, reading at most [`HEADER_BYTES`] bytes.
#[must_use]
pub fn check_file(path: &Path, format: ExportFormat) -> FileCheck {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == IoKind::NotFound => return FileCheck::Missing,
        Err(e) => return unreadable("its size could not be read", &e),
    };
    if !meta.is_file() {
        return FileCheck::Unreadable("it is not a file".to_owned());
    }
    let head = match read_head(path) {
        Ok(head) => head,
        Err(e) => return unreadable("it could not be read", &e),
    };
    FileCheck::Read(FileFacts {
        bytes: meta.len(),
        native: head.starts_with(&NATIVE_SIGNATURE),
        signature: StartRule::of(format).judge(&head),
    })
}

/// The first [`HEADER_BYTES`] bytes of the file at `path` (fewer when it is shorter).
fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut head = Vec::new();
    File::open(path)?.take(HEADER_BYTES).read_to_end(&mut head)?;
    Ok(head)
}

/// A file that could not be read: `what` failed, and the error's kind.
fn unreadable(what: &str, error: &std::io::Error) -> FileCheck {
    FileCheck::Unreadable(format!("{what} ({})", error.kind()))
}

#[cfg(test)]
mod tests;
