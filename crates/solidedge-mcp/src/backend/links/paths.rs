// SPDX-License-Identifier: MIT OR Apache-2.0
//! The path rules of `se_links` and `se_links_repoint`, over a small [`Files`] trait so they are
//! tested without real network drives or locked files.
//!
//! Every path the user gives must be absolute and not a network path (`\\server\share`, with
//! either slash): merely looking such a path up signs in to the server it names. A mapped drive
//! letter is taken, since the user connected it. Links inside a file are looked up on a server
//! only when it is the root file's own ([`other_server`]), and otherwise only on a drive letter.
//!
//! A path is made canonical (`std::fs::canonicalize`, which resolves `..`, symlinks and junctions and gives the `\\?\` form, which is then
//! taken off), so "inside the folder" is decided on the real location. For a repoint the
//! folder must not be a drive root, nothing written may be on a network drive (a UNC path, or a
//! drive letter Windows reports as remote; a mapped drive's canonical form is UNC already), and
//! the document must be writable and not open elsewhere: it is opened for reading and writing
//! with no sharing and closed again at once, which changes nothing in it.

use std::fs::OpenOptions;
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use se_com::volume::{DriveKind, drive_kind};

use super::{LINKED_KINDS, extension, split_member};
use crate::live::{MAX_PATH_CHARS, safe_text, same_file_name};

/// The longest path the link tools take, in bytes.
pub const MAX_PATH_BYTES: usize = 2048;

/// What the path rules ask of the file system.
pub trait Files {
    /// The canonical form of `path` (`std::fs::canonicalize`).
    ///
    /// # Errors
    ///
    /// When `path` does not exist or cannot be reached.
    fn canonical(&self, path: &Path) -> io::Result<PathBuf>;
    /// Whether `path` is a file.
    fn is_file(&self, path: &Path) -> bool;
    /// Whether `path` is a folder.
    fn is_dir(&self, path: &Path) -> bool;
    /// Whether the drive with this letter is a network drive.
    fn is_remote_drive(&self, letter: char) -> bool;
    /// Whether `path` is marked read-only.
    ///
    /// # Errors
    ///
    /// When its attributes cannot be read.
    fn is_read_only(&self, path: &Path) -> io::Result<bool>;
    /// Open `path` for reading and writing with no sharing, and close it at once.
    ///
    /// # Errors
    ///
    /// When another program has it open, or it cannot be written.
    fn open_exclusive(&self, path: &Path) -> io::Result<()>;
}

/// The real file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskFiles;

impl Files for DiskFiles {
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn is_remote_drive(&self, letter: char) -> bool {
        drive_kind(letter) == DriveKind::Remote
    }

    fn is_read_only(&self, path: &Path) -> io::Result<bool> {
        std::fs::metadata(path).map(|m| m.permissions().readonly())
    }

    fn open_exclusive(&self, path: &Path) -> io::Result<()> {
        // No `create` and no `truncate`: an existing file is opened as it is, and nothing is
        // written before it is closed again (dropped).
        OpenOptions::new().read(true).write(true).share_mode(0).open(path).map(drop)
    }
}

/// `path` without the `\\?\` prefix: `\\?\C:\x` is `C:\x`, `\\?\UNC\srv\share\x` is
/// `\\srv\share\x`. `None` for a path that is not valid Unicode.
#[must_use]
pub fn plain(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{rest}"));
    }
    Some(text.strip_prefix(r"\\?\").unwrap_or(text).to_owned())
}

/// What `path` names after two leading slashes of either kind: the server of a network path
/// (`.` or `?` for a device path). `None` for a path that starts otherwise.
#[must_use]
pub fn server_of(path: &str) -> Option<&str> {
    let slash = ['\\', '/'];
    let rest = path.trim_start().strip_prefix(slash)?.strip_prefix(slash)?;
    rest.split(slash).next()
}

/// Whether `path` is `X:\` and more (either slash): a local or mapped drive.
fn on_drive(path: &str) -> bool {
    let mut chars = path.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && matches!(chars.next(), Some('\\' | '/'))
}

/// Whether `path` is anything but a path on a drive letter or on the server `root` is on.
/// Every other form (device and `\??\` paths, odd or relative ones) counts as another server,
/// so that a form not thought of is never looked up.
#[must_use]
pub fn other_server(root: &str, path: &str) -> bool {
    let same = match (server_of(path), server_of(root)) {
        (Some(server), Some(own)) => {
            !path.starts_with(char::is_whitespace)
                && !matches!(server, "" | "." | "?")
                && same_file_name(server, own)
        }
        _ => false,
    };
    !same && !on_drive(path)
}

/// `text` in double quotes, made safe to show.
fn quoted(text: &str) -> String {
    format!("\"{}\"", safe_text(text, MAX_PATH_CHARS))
}

/// `text` (trimmed) as an absolute path.
///
/// # Errors
///
/// When it is empty, too long, relative, a device path (`\\.\`, `\\?\`) or a network path.
pub fn absolute(what: &str, text: &str) -> Result<PathBuf, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("Give `{what}`: an absolute path."));
    }
    if text.len() > MAX_PATH_BYTES {
        return Err(format!(
            "`{what}` is {} bytes long, over the {MAX_PATH_BYTES}-byte limit.",
            text.len()
        ));
    }
    if text.starts_with(r"\\.\") || text.starts_with(r"\\?\") {
        return Err(format!("`{what}` {} is a device path; give a plain path.", quoted(text)));
    }
    if server_of(text).is_some() {
        return Err(format!(
            "`{what}` {} is a network path; give it with the drive letter the share is mapped to.",
            quoted(text)
        ));
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(format!(
            "`{what}` {} is not an absolute path; give the full path, such as C:\\Work\\a.asm.",
            quoted(text)
        ));
    }
    Ok(path.to_path_buf())
}

/// The canonical, plain form of `path`, which must exist.
fn canonical(files: &dyn Files, what: &str, path: &Path) -> Result<String, String> {
    let shown = quoted(&path.to_string_lossy());
    let canonical = files.canonical(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => format!("`{what}` {shown} does not exist."),
        _ => format!("`{what}` {shown} cannot be reached ({e})."),
    })?;
    plain(&canonical).ok_or_else(|| format!("`{what}` {shown} is not a valid Unicode path."))
}

/// The canonical path of the existing Solid Edge file `text` names.
///
/// # Errors
///
/// When it is not absolute, does not exist, is not a file, or is not one of [`LINKED_KINDS`].
pub fn existing_file(files: &dyn Files, what: &str, text: &str) -> Result<String, String> {
    let path = absolute(what, text)?;
    let found = canonical(files, what, &path)?;
    if !files.is_file(Path::new(&found)) {
        return Err(format!("`{what}` {} is not a file.", quoted(&found)));
    }
    if !extension(&found).is_some_and(|e| LINKED_KINDS.contains(&e.as_str())) {
        return Err(format!(
            "`{what}` {} is not a Solid Edge file with links (.asm, .par, .psm, .dft or .pwd).",
            quoted(&found)
        ));
    }
    Ok(found)
}

/// The canonical path of the existing folder `text` names.
///
/// # Errors
///
/// When it is not absolute, does not exist or is not a folder.
pub fn existing_folder(files: &dyn Files, what: &str, text: &str) -> Result<String, String> {
    let path = absolute(what, text)?;
    let found = canonical(files, what, &path)?;
    if !files.is_dir(Path::new(&found)) {
        return Err(format!("`{what}` {} is not a folder.", quoted(&found)));
    }
    Ok(found)
}

/// `path` relative to the folder `base` when it lies inside it (compared by Windows rules,
/// ignoring case), else `None`.
#[must_use]
pub fn relative<'a>(base: &str, path: &'a str) -> Option<&'a str> {
    let base = base.trim_end_matches(['\\', '/']);
    let count = base.chars().count();
    let (end, _) = path.char_indices().nth(count)?;
    let head = path.get(..end)?;
    if !same_file_name(head, base) {
        return None;
    }
    let rest = path.get(end..)?.strip_prefix(['\\', '/'])?;
    if rest.is_empty() { None } else { Some(rest) }
}

/// Whether `path` lies inside the folder `folder`.
#[must_use]
pub fn inside(folder: &str, path: &str) -> bool {
    relative(folder, path).is_some()
}

/// The folder part of `path` (before its last separator); `""` when it has none.
#[must_use]
pub fn dir_of(path: &str) -> &str {
    path.rfind(['\\', '/']).and_then(|at| path.get(..at)).unwrap_or("")
}

/// Whether the canonical `path` is on a network drive: a UNC path, a drive letter Windows
/// reports as remote, or a form that is neither (counted as network, to be safe).
#[must_use]
pub fn on_network(files: &dyn Files, path: &str) -> bool {
    if path.starts_with(r"\\") {
        return true;
    }
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => files.is_remote_drive(letter),
        _ => true,
    }
}

/// Whether the canonical `path` is a drive root (`C:\`) or a share root (`\\srv\share\`).
#[must_use]
pub fn is_root(path: &str) -> bool {
    Path::new(path).parent().is_none()
}

/// The paths of one repoint as given.
#[derive(Debug, Clone, Copy)]
pub struct RepointInput<'a> {
    /// The document whose links change.
    pub file: &'a str,
    /// The folder everything must lie in.
    pub folder: &'a str,
    /// The new targets, each possibly with `!member`.
    pub targets: &'a [String],
}

/// The paths of one repoint, checked and canonical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepointPaths {
    /// The document.
    pub file: String,
    /// The folder.
    pub folder: String,
    /// The new targets, in order, a member kept.
    pub targets: Vec<String>,
}

/// Check the paths of a repoint, all of them, before anything is opened: see the module notes.
///
/// # Errors
///
/// Every reason found, one sentence each.
pub fn check_repoint(
    files: &dyn Files,
    input: &RepointInput<'_>,
) -> Result<RepointPaths, Vec<String>> {
    let folder = check_folder(files, input.folder).map_err(|e| vec![e])?;
    let mut reasons = Vec::new();
    let file = match check_document(files, input.file, &folder) {
        Ok(file) => Some(file),
        Err(reason) => {
            reasons.push(reason);
            None
        }
    };
    let mut targets = Vec::with_capacity(input.targets.len());
    for text in input.targets {
        match check_target(files, text, &folder) {
            Ok(target) => targets.push(target),
            Err(reason) => reasons.push(reason),
        }
    }
    match file {
        Some(file) if reasons.is_empty() => Ok(RepointPaths { file, folder, targets }),
        _ => Err(reasons),
    }
}

/// The folder of a repoint: existing, not a drive root, not on a network drive.
fn check_folder(files: &dyn Files, text: &str) -> Result<String, String> {
    let folder = existing_folder(files, "folder", text)?;
    if is_root(&folder) {
        return Err(format!(
            "`folder` {} is a drive root; give the folder of the files to change.",
            quoted(&folder)
        ));
    }
    if on_network(files, &folder) {
        return Err(format!(
            "`folder` {} is on a network drive; files there are not changed (shared libraries \
             live there). Copy the files to a local folder first.",
            quoted(&folder)
        ));
    }
    Ok(folder)
}

/// The document of a repoint: an existing Solid Edge file inside `folder`, local, writable and
/// not open elsewhere.
fn check_document(files: &dyn Files, text: &str, folder: &str) -> Result<String, String> {
    let file = existing_file(files, "file", text)?;
    let shown = quoted(&file);
    if !inside(folder, &file) {
        return Err(format!("`file` {shown} is not inside `folder` {}.", quoted(folder)));
    }
    if on_network(files, &file) {
        return Err(format!("`file` {shown} is on a network drive; it is not changed."));
    }
    let path = Path::new(&file);
    match files.is_read_only(path) {
        Ok(false) => {}
        Ok(true) => {
            return Err(format!("`file` {shown} is read-only; it is not changed."));
        }
        Err(e) => return Err(format!("`file` {shown} cannot be checked ({e}).")),
    }
    files.open_exclusive(path).map_err(|e| {
        format!(
            "`file` {shown} cannot be opened for writing alone ({e}); it is probably open in \
             Solid Edge, Design Manager or another program. Close it there and try again."
        )
    })?;
    Ok(file)
}

/// One new target: an existing Solid Edge file inside `folder`, a `!member` kept.
fn check_target(files: &dyn Files, text: &str, folder: &str) -> Result<String, String> {
    let (file, member) = split_member(text.trim());
    let found = existing_file(files, "to", file)?;
    if !inside(folder, &found) {
        return Err(format!(
            "`to` {} is not inside `folder` {}; every new target must lie in it.",
            quoted(&found),
            quoted(folder)
        ));
    }
    Ok(match member {
        Some(member) => format!("{found}!{member}"),
        None => found,
    })
}

#[cfg(test)]
pub(crate) mod tests;
