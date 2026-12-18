// SPDX-License-Identifier: MIT OR Apache-2.0
//! The path checks of `se_open`, `se_save` and `se_export`, on the real file system, before
//! anything is sent.
//!
//! `se_open` takes an existing, non-empty Solid Edge file: the shape rules of
//! [`file_path`](crate::backend::file_path), an extension of [`OPEN_EXTENSIONS`], then the
//! canonical form (`..`, links and junctions resolved; the `\\?\` prefix taken off), which must
//! still be on a drive letter. `se_save`'s new file follows the rules of `se_drawing`'s PDF
//! copy: a folder that exists, a file that does not, the extension of the document's kind, and
//! no network drive (a UNC path, or a drive Windows reports as remote), the check
//! `se_links_repoint` uses. `se_export`'s new file shares the last three ([`local_new_file`]).

use std::fs;
use std::io::ErrorKind as IoKind;
use std::path::Path;

use super::{DocumentRefusal, MAX_DOCUMENT_PATH_BYTES, OPEN_EXTENSIONS, OpenSpec, kind_extension};
use crate::backend::DocumentKind;
use crate::backend::file_path::{check_shape, free, has_extension};
use crate::backend::links::paths::{DiskFiles, on_network, plain};

/// The example of a good `path`.
const OPEN_EXAMPLE: &str = r"C:\Work\bracket.par";
/// What `free` calls the new file.
const NEW_FILE: &str = "file";

/// `se_open`'s path, checked: see the module notes. The sentences quote no path.
///
/// # Errors
///
/// A sentence naming what is wrong.
pub fn check_open_path(text: &str) -> Result<OpenSpec, String> {
    if text.len() > MAX_DOCUMENT_PATH_BYTES {
        return Err(format!("`path` is longer than {MAX_DOCUMENT_PATH_BYTES} bytes; shorten it."));
    }
    let given = text.trim();
    let path = Path::new(given);
    check_shape(path, "path", OPEN_EXAMPLE)?;
    if !has_extension(path, &OPEN_EXTENSIONS) {
        return Err(extension_sentence());
    }
    let canonical = fs::canonicalize(path).map_err(|e| match e.kind() {
        IoKind::NotFound => "`path` does not exist (Solid Edge would show a dialog for a missing \
                             file); check the name and the folder."
            .to_owned(),
        other => format!("`path` cannot be reached ({other})."),
    })?;
    let Some(full) = plain(&canonical) else {
        return Err("`path` is not a valid Unicode path.".to_owned());
    };
    if full.starts_with(r"\\") {
        return Err("`path` leads to a network share; give it with the drive letter of a local \
                    or mapped drive that holds the file itself."
            .to_owned());
    }
    if !has_extension(Path::new(&full), &OPEN_EXTENSIONS) {
        return Err(extension_sentence());
    }
    check_regular_file(Path::new(&full))?;
    Ok(OpenSpec { path: full, given: given.to_owned() })
}

fn extension_sentence() -> String {
    "`path` must name a Solid Edge file ending in .par, .psm, .asm, .dft or .pwd (Solid Edge \
     shows a dialog for other files)."
        .to_owned()
}

/// A regular file that is not empty.
fn check_regular_file(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("`path` cannot be read ({}).", e.kind()))?;
    if !meta.is_file() {
        return Err("`path` is not a file.".to_owned());
    }
    if meta.len() == 0 {
        return Err("`path` is an empty file; Solid Edge cannot open it.".to_owned());
    }
    Ok(())
}

/// `se_save`'s new file for a document of `kind`, checked: see the module notes. Answers the
/// path with its folder in canonical form, which is what `SaveAs` gets.
///
/// # Errors
///
/// A sentence naming what is wrong; the path is quoted only through the caller.
pub fn check_save_as_path(text: &str, kind: DocumentKind) -> Result<String, String> {
    if text.len() > MAX_DOCUMENT_PATH_BYTES {
        return Err(format!("`as` is longer than {MAX_DOCUMENT_PATH_BYTES} bytes; shorten it."));
    }
    let Some(extension) = kind_extension(kind) else {
        return Err(format!(
            "This {} document is not saved as a new file: no file extension is known for its \
             kind.",
            kind.label()
        ));
    };
    let path = Path::new(text.trim());
    check_shape(path, "as", &format!(r"C:\Work\bracket.{extension}"))?;
    if !has_extension(path, &[extension]) {
        return Err(format!("`as` must end in .{extension} for this {} document.", kind.label()));
    }
    local_new_file(path, "as")
}

/// The new file `path` (its shape and extension already checked), named `field` in the
/// sentences: its folder exists and is not on a network drive, and nothing is at the file yet.
/// Answers the path with its folder in canonical form, which is what Solid Edge gets.
/// `se_save`'s `as` and `se_export`'s `path` share it.
///
/// # Errors
///
/// A sentence naming what is wrong; the path is quoted only through the caller.
pub fn local_new_file(path: &Path, field: &str) -> Result<String, String> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(format!("`{field}` must name a file in a folder."));
    };
    let folder = fs::canonicalize(parent)
        .ok()
        .filter(|_| parent.is_dir())
        .and_then(|p| plain(&p))
        .ok_or_else(|| format!("`{field}`'s folder does not exist; give a folder that exists."))?;
    if on_network(&DiskFiles, &folder) {
        return Err(format!(
            "`{field}` is on a network drive; this server does not write there. Give a file in \
             a local folder."
        ));
    }
    let target = Path::new(&folder).join(name);
    free(&target, NEW_FILE)?;
    target.to_str().map(str::to_owned).ok_or_else(|| format!("`{field}` is not valid Unicode."))
}

/// The check of [`check_save_as_path`] again, right before `SaveAs`: nothing may be at `path`.
///
/// # Errors
///
/// [`DocumentRefusal::TargetTaken`] when something is there or that cannot be told.
pub fn still_free(path: &str) -> Result<(), DocumentRefusal> {
    free(Path::new(path), NEW_FILE).map_err(DocumentRefusal::TargetTaken)
}

/// The same check right before `SaveCopyAs` (`se_export`).
///
/// # Errors
///
/// [`DocumentRefusal::ExportTargetTaken`] when something is there or that cannot be told.
pub fn still_free_for_export(path: &str) -> Result<(), DocumentRefusal> {
    free(Path::new(path), NEW_FILE).map_err(DocumentRefusal::ExportTargetTaken)
}

/// Whether a document's own file at `path` is on a network drive: its canonical form when it
/// can be had, else the path as Solid Edge reports it.
#[must_use]
pub fn own_file_on_network(path: &str) -> bool {
    let canonical = fs::canonicalize(path).ok().and_then(|p| plain(&p));
    on_network(&DiskFiles, canonical.as_deref().unwrap_or(path))
}

/// The size of the file at `path`, `None` when no file is there.
#[must_use]
pub fn file_size(path: &str) -> Option<u64> {
    fs::metadata(path).ok().filter(fs::Metadata::is_file).map(|m| m.len())
}

/// The kind a file's extension stands for, `None` for another extension.
#[must_use]
pub fn kind_from_extension(path: &str) -> Option<DocumentKind> {
    let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "par" => Some(DocumentKind::Part),
        "psm" => Some(DocumentKind::SheetMetal),
        "asm" => Some(DocumentKind::Assembly),
        "dft" => Some(DocumentKind::Draft),
        "pwd" => Some(DocumentKind::Weldment),
        _ => None,
    }
}
