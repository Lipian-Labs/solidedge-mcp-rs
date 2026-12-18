// SPDX-License-Identifier: MIT OR Apache-2.0
//! The path rules shared by every tool that names a file for Solid Edge to read or write:
//! `se_drawing`'s PDF copy, `se_open`'s document and `se_save`'s new file.
//!
//! Solid Edge shows a modal dialog (and the call never returns) for a file it cannot open or
//! one it would overwrite, so the shape of a path is checked before anything is sent:
//! [`check_shape`] takes only an absolute path on a drive letter made of plain names, with no
//! device or UNC form, no `.` or `..` part, no character a file name cannot hold and no
//! reserved device name; [`free`] tells whether nothing is at a path yet. Every sentence names
//! the argument it is about and quotes no path, so the caller adds the path made safe.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind as IoKind;
use std::path::{Component, Path, Prefix};

/// Device names Windows reserves in every folder, compared without case and extension.
const RESERVED_NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
/// Characters a Windows file name cannot hold (`:` only after the drive letter).
const BAD_CHARS: [char; 7] = ['<', '>', '"', '|', '?', '*', ':'];
/// The length of a numbered device name such as `COM1` or `LPT9`.
const NUMBERED_DEVICE_LEN: usize = 4;
/// The length of the prefix of a numbered device name (`COM`, `LPT`).
const DEVICE_PREFIX_LEN: usize = 3;

/// The shape of `path`: a drive letter, a root, then plain names that a file name can hold.
/// `field` names the argument in the sentence and `example` shows a good path.
///
/// # Errors
///
/// A sentence naming what is wrong.
pub fn check_shape(path: &Path, field: &str, example: &str) -> Result<(), String> {
    let mut parts = path.components();
    let drive = matches!(
        parts.next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))
    );
    if !drive || parts.next() != Some(Component::RootDir) {
        return Err(format!(
            "`{field}` must be an absolute path on a drive, like {example} (no relative, UNC or \
             device path)."
        ));
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(format!("`{field}` must not hold `.` or `..` parts."));
        };
        check_name(name, field)?;
    }
    Ok(())
}

/// One name of a path: no odd characters, no reserved device name, no trailing dot or blank.
fn check_name(name: &OsStr, field: &str) -> Result<(), String> {
    let Some(name) = name.to_str() else {
        return Err(format!("`{field}` is not valid Unicode."));
    };
    if name.chars().any(|c| c.is_control() || BAD_CHARS.contains(&c)) {
        return Err(format!(
            "`{field}` holds a character a file name cannot hold (< > \" | ? * : or a control \
             character)."
        ));
    }
    if name.ends_with(['.', ' ']) {
        return Err(format!("A name in `{field}` ends in a dot or a blank; Windows drops those."));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let numbered = |prefix: &str| {
        stem.len() == NUMBERED_DEVICE_LEN
            && stem.get(..DEVICE_PREFIX_LEN).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            && stem.chars().next_back().is_some_and(|c| c.is_ascii_digit())
    };
    let reserved = RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(stem));
    if reserved || numbered("COM") || numbered("LPT") {
        return Err(format!(
            "`{field}` uses the reserved device name {stem}; choose another name."
        ));
    }
    Ok(())
}

/// Whether the file name of `path` has a stem and one of `extensions` (ASCII case ignored).
#[must_use]
pub fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    let known = path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)));
    known && path.file_stem().is_some_and(|s| !s.is_empty())
}

/// Whether nothing is at `path` (a dangling link counts as something), or the sentence why
/// not; `noun` names the file, e.g. "PDF file".
///
/// # Errors
///
/// When something is there, or whether it is cannot be told.
pub fn free(path: &Path, noun: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!(
            "The {noun} exists already; this server never overwrites a file, so give a new file \
             name."
        )),
        Err(e) if e.kind() == IoKind::NotFound => Ok(()),
        Err(e) => Err(format!("Whether the {noun} exists could not be told ({}).", e.kind())),
    }
}

#[cfg(test)]
mod tests;
