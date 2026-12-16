// SPDX-License-Identifier: MIT OR Apache-2.0
//! Recognising what a user points at (an archive, a folder or the help file) by its structure,
//! and reading an archive's central directory with every safety check applied up front.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use zip::{CompressionMethod, ZipArchive};

use super::eocd::{EocdError, read_directory};
use super::layout::{API_SAMPLES, HELP_FILE, Kind, SDK_DIR, child, has_extension};
use super::{
    MAX_ARCHIVE_ENTRIES, MAX_CENTRAL_DIRECTORY_BYTES, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES, SdkError,
    UnsafeReason,
};

/// What a source is, from [`identify_source`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    /// The SDK archive: a zip whose single top-level folder `SDK` holds the help file and
    /// `API_Samples`.
    SdkArchive,
    /// The sample-programs archive: a zip of several top-level project folders, most of them
    /// holding a solution, project or readme file.
    SampleProgramsArchive,
    /// An extracted SDK folder (holding the help file and `API_Samples`), or a folder holding one
    /// called `SDK`.
    SdkFolder,
    /// An extracted sample-programs folder: several project folders, most with a solution,
    /// project or readme file.
    SampleProgramsFolder,
    /// A compiled help file (`.chm`).
    HelpFile,
    /// None of these; the reason says what was found and what was expected.
    Unknown {
        /// What was found and what was expected, for the user.
        reason: String,
    },
}

/// The extensions that mark a project folder, compared case-insensitively.
const PROJECT_EXTENSIONS: [&str; 6] = ["sln", "csproj", "vbproj", "vcxproj", "vcproj", "vbp"];

/// The first bytes of a compiled help file.
const CHM_MAGIC: &[u8; 4] = b"ITSF";
/// The first bytes of a zip archive (a local file header, or the end record of an empty one).
const ZIP_MAGICS: [&[u8; 4]; 2] = [b"PK\x03\x04", b"PK\x05\x06"];

/// How many entries the folder recognition looks at before deciding.
const MAX_SCAN_ENTRIES: usize = 20_000;
/// How deep below a candidate project folder the folder recognition looks.
const MAX_SCAN_DEPTH: usize = 6;

const EXPECTED: &str = "expected the SDK archive (one top-level `SDK` folder holding `sesdk.chm` \
                        and `API_Samples`), the sample-programs archive (several project \
                        folders), one of them extracted, or the help file `sesdk.chm`";

/// Whether a file name marks a project folder: a solution or project file, or a readme.
fn is_project_marker(name: &str) -> bool {
    PROJECT_EXTENSIONS.iter().any(|ext| has_extension(name, ext))
        || name.to_ascii_lowercase().starts_with("readme")
}

/// Recognise what `path` is by its structure, never by its name: for an archive only the central
/// directory is read, after its end record passed the caps. Anything not recognised or refused
/// comes back as [`SourceKind::Unknown`] with a reason the user can act on. Only regular files
/// and folders are opened; anything else (a pipe, a device) is refused unopened.
#[must_use]
pub fn identify_source(path: &Path) -> SourceKind {
    match classify(path) {
        Ok((kind, _)) => kind,
        Err(err) => SourceKind::Unknown { reason: err.to_string() },
    }
}

/// [`identify_source`], plus the folder to copy from for a folder source. An archive refused by
/// a cap comes back as that typed error.
pub(crate) fn classify(path: &Path) -> Result<(SourceKind, Option<PathBuf>), SdkError> {
    let unknown = |reason: String| Ok((SourceKind::Unknown { reason }, None));
    let Ok(meta) = fs::metadata(path) else {
        return unknown("it does not exist or cannot be read".to_owned());
    };
    if meta.is_dir() {
        return Ok(classify_folder(path));
    }
    if !meta.is_file() {
        return unknown(format!("it is not a regular file or folder; {EXPECTED}"));
    }
    let mut magic = [0u8; 4];
    let read = File::open(path).and_then(|mut f| f.read_exact(&mut magic));
    if read.is_err() {
        return unknown(format!("it is too short or cannot be read; {EXPECTED}"));
    }
    if &magic == CHM_MAGIC {
        return Ok((SourceKind::HelpFile, None));
    }
    if !ZIP_MAGICS.contains(&&magic) {
        return unknown(format!(
            "it is neither a zip archive nor a compiled help file; {EXPECTED}"
        ));
    }
    match read_names(path) {
        Ok(names) => Ok((classify_names(&names), None)),
        Err(
            err @ (SdkError::TooManyEntries { .. }
            | SdkError::CentralDirectoryTooLarge { .. }
            | SdkError::ArchiveLayout { .. }),
        ) => Err(err),
        Err(err) => unknown(format!("{err}; {EXPECTED}")),
    }
}

/// The entry names of a zip archive, from its central directory only.
fn read_names(path: &Path) -> Result<Vec<String>, SdkError> {
    let archive = open(path)?;
    archive
        .file_names()
        .map(|name| name.map(|n| n.into_owned()).map_err(|e| zip_err(path, e)))
        .collect()
}

fn zip_err(path: &Path, source: zip::result::ZipError) -> SdkError {
    SdkError::Archive { path: path.to_path_buf(), source: Box::new(source) }
}

/// Open `path` for reading only when it is a regular file (links followed): a pipe or device
/// would block or misbehave on open.
pub(crate) fn open_regular(path: &Path) -> Result<File, SdkError> {
    let meta = fs::metadata(path).map_err(|e| SdkError::io(path, e))?;
    if !meta.is_file() {
        return Err(SdkError::NotRecognised {
            path: path.to_path_buf(),
            reason: "it is not a regular file".to_owned(),
        });
    }
    File::open(path).map_err(|e| SdkError::io(path, e))
}

/// Open a zip archive: read its end record first ([`super::eocd`]), refusing an ambiguous one
/// and checking the caps; then let the zip reader parse the central directory; then check that
/// the reader opened the same record (count, directory start, comment, nothing prepended).
pub(crate) fn open(path: &Path) -> Result<ZipArchive<File>, SdkError> {
    let mut file = open_regular(path)?;
    let directory = read_directory(&mut file).map_err(|err| match err {
        EocdError::Io(e) => SdkError::io(path, e),
        EocdError::Malformed(what) => {
            SdkError::Archive { path: path.to_path_buf(), source: what.into() }
        }
        EocdError::Ambiguous => SdkError::ArchiveLayout {
            path: path.to_path_buf(),
            reason: "more than one end-of-central-directory record could be read".to_owned(),
        },
        EocdError::TrailingBytes => SdkError::ArchiveLayout {
            path: path.to_path_buf(),
            reason: "bytes follow the end-of-central-directory record".to_owned(),
        },
    })?;
    let too_many = |count: u64| SdkError::TooManyEntries {
        path: path.to_path_buf(),
        count: usize::try_from(count).unwrap_or(usize::MAX),
        limit: MAX_ARCHIVE_ENTRIES,
    };
    if directory.entries > u64::try_from(MAX_ARCHIVE_ENTRIES).unwrap_or(u64::MAX) {
        return Err(too_many(directory.entries));
    }
    if directory.size > MAX_CENTRAL_DIRECTORY_BYTES {
        return Err(SdkError::CentralDirectoryTooLarge {
            path: path.to_path_buf(),
            size: directory.size,
            limit: MAX_CENTRAL_DIRECTORY_BYTES,
        });
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| SdkError::io(path, e))?;
    let archive = ZipArchive::new(file).map_err(|e| zip_err(path, e))?;
    // The record may lie; the reader's own count is checked too.
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(too_many(u64::try_from(archive.len()).unwrap_or(u64::MAX)));
    }
    // The zip reader must have opened the record the preflight read: same entry count, same
    // central directory start, same comment, nothing prepended. It does not expose the directory
    // size. (Its count drops duplicate names, which `plan` refuses separately.)
    let count_matches = archive.has_duplicate_names()
        || u64::try_from(archive.len()).ok() == Some(directory.entries);
    let mismatch = if !count_matches {
        Some(format!(
            "the end record declares {} entries but the zip reader found {}",
            directory.entries,
            archive.len()
        ))
    } else if archive.offset() != 0 {
        Some(format!("{} bytes come before the archive", archive.offset()))
    } else if archive.central_directory_start() != directory.offset {
        Some(format!(
            "the end record puts the central directory at {} but the zip reader read it at {}",
            directory.offset,
            archive.central_directory_start()
        ))
    } else if archive.comment().len() != directory.comment_len {
        Some("the zip reader read a different end record".to_owned())
    } else {
        None
    };
    match mismatch {
        Some(reason) => Err(SdkError::ArchiveLayout { path: path.to_path_buf(), reason }),
        None => Ok(archive),
    }
}

/// The non-empty components of an entry name, split at `/` and `\`.
fn components(name: &str) -> Vec<&str> {
    name.split(['/', '\\']).filter(|c| !c.is_empty() && *c != ".").collect()
}

/// Recognise an archive from its entry names.
fn classify_names(names: &[String]) -> SourceKind {
    let unknown = |reason: String| SourceKind::Unknown { reason };
    if names.is_empty() {
        return unknown(format!("the archive is empty; {EXPECTED}"));
    }
    // Top-level name (lower case) -> (name as stored, project marker found, holds entries).
    let mut tops: BTreeMap<String, (String, bool, bool)> = BTreeMap::new();
    let mut loose_files = 0usize;
    for name in names {
        let parts = components(name);
        let Some((first, rest)) = parts.split_first() else {
            continue;
        };
        let is_dir_entry = name.ends_with('/') || name.ends_with('\\');
        if rest.is_empty() && !is_dir_entry {
            loose_files = loose_files.saturating_add(1);
            continue;
        }
        let top =
            tops.entry(first.to_ascii_lowercase()).or_insert(((*first).to_owned(), false, false));
        if let Some(last) = rest.last() {
            top.2 = true;
            if !is_dir_entry && is_project_marker(last) {
                top.1 = true;
            }
        }
    }
    if tops.len() == 1 && loose_files == 0 {
        let Some((key, (shown, _, _))) = tops.iter().next() else {
            return unknown(format!("the archive holds no folder; {EXPECTED}"));
        };
        if !key.eq_ignore_ascii_case(SDK_DIR) {
            return unknown(format!(
                "its single top-level folder is `{shown}`, not `SDK`; {EXPECTED}"
            ));
        }
        let has = |want: &str, dir: bool| {
            names.iter().any(|name| {
                let parts = components(name);
                let is_dir = name.ends_with('/') || name.ends_with('\\');
                match parts.as_slice() {
                    [_, second] => second.eq_ignore_ascii_case(want) && is_dir == dir,
                    [_, second, ..] => dir && second.eq_ignore_ascii_case(want),
                    _ => false,
                }
            })
        };
        if has(HELP_FILE, false) && has(API_SAMPLES, true) {
            return SourceKind::SdkArchive;
        }
        return unknown(format!("its `SDK` folder lacks `sesdk.chm` or `API_Samples`; {EXPECTED}"));
    }
    if tops.keys().any(|k| k.eq_ignore_ascii_case(SDK_DIR)) {
        return unknown(format!(
            "it holds an `SDK` folder next to other top-level entries; {EXPECTED}"
        ));
    }
    let folders: Vec<bool> = tops.values().filter(|t| t.2).map(|t| t.1).collect();
    majority(folders.len(), folders.iter().filter(|m| **m).count()).map_or_else(
        |reason| unknown(format!("{reason}; {EXPECTED}")),
        |()| SourceKind::SampleProgramsArchive,
    )
}

/// The sample-programs rule: at least two folders, and more than half of them projects.
fn majority(folders: usize, projects: usize) -> Result<(), String> {
    if folders < 2 {
        return Err(format!("it holds {folders} top-level folder(s), not a set of projects"));
    }
    if projects.saturating_mul(2) <= folders {
        return Err(format!(
            "only {projects} of its {folders} top-level folders hold a solution, project or \
             readme file"
        ));
    }
    Ok(())
}

/// Recognise a folder.
fn classify_folder(path: &Path) -> (SourceKind, Option<PathBuf>) {
    let is_sdk = |dir: &Path| {
        child(dir, HELP_FILE, Kind::File).is_some() && child(dir, API_SAMPLES, Kind::Dir).is_some()
    };
    if is_sdk(path) {
        return (SourceKind::SdkFolder, Some(path.to_path_buf()));
    }
    if let Some(sdk) = child(path, SDK_DIR, Kind::Dir).filter(|d| is_sdk(d)) {
        return (SourceKind::SdkFolder, Some(sdk));
    }
    let Ok(entries) = fs::read_dir(path) else {
        return (SourceKind::Unknown { reason: "the folder cannot be listed".to_owned() }, None);
    };
    let mut budget = MAX_SCAN_ENTRIES;
    let (mut folders, mut projects) = (0usize, 0usize);
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    subdirs.sort();
    for dir in subdirs {
        folders = folders.saturating_add(1);
        if holds_project(&dir, &mut budget) {
            projects = projects.saturating_add(1);
        }
    }
    match majority(folders, projects) {
        Ok(()) => (SourceKind::SampleProgramsFolder, Some(path.to_path_buf())),
        Err(reason) => (SourceKind::Unknown { reason: format!("{reason}; {EXPECTED}") }, None),
    }
}

/// Whether a solution, project or readme file lies within [`MAX_SCAN_DEPTH`] of `dir`. Links
/// are not followed; `budget` bounds the entries looked at across calls.
fn holds_project(dir: &Path, budget: &mut usize) -> bool {
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Some(left) = budget.checked_sub(1) else {
                return false;
            };
            *budget = left;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_file() && is_project_marker(&entry.file_name().to_string_lossy()) {
                return true;
            }
            if kind.is_dir() && depth < MAX_SCAN_DEPTH {
                stack.push((entry.path(), depth.saturating_add(1)));
            }
        }
    }
    false
}

/// One archive entry, checked and with its destination components.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// Index in the archive.
    pub index: usize,
    /// The name as stored.
    pub name: String,
    /// The destination below the target folder, as safe components (may be empty for the
    /// stripped top folder).
    pub parts: Vec<String>,
    /// A folder entry.
    pub is_dir: bool,
    /// The uncompressed size the central directory declares.
    pub size: u64,
}

/// Read and check every entry of an archive from its central directory, before anything is
/// written. `strip` drops a leading top-level folder of that name (case-insensitive); entries
/// outside it are refused.
pub(crate) fn plan(
    path: &Path,
    archive: &ZipArchive<File>,
    strip: Option<&str>,
) -> Result<Vec<Entry>, SdkError> {
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(SdkError::TooManyEntries {
            path: path.to_path_buf(),
            count: archive.len(),
            limit: MAX_ARCHIVE_ENTRIES,
        });
    }
    let refuse = |entry: &str, reason| SdkError::UnsafeEntry {
        path: path.to_path_buf(),
        entry: entry.to_owned(),
        reason,
    };
    if archive.has_duplicate_names() {
        return Err(refuse("(a repeated name)", UnsafeReason::Duplicate));
    }
    let mut entries = Vec::with_capacity(archive.len());
    let mut checker = Checker::new(path, strip.is_some());
    for index in 0..archive.len() {
        let data = archive.by_index_data(index).map_err(|e| zip_err(path, e))?;
        let name = data.name().map_err(|e| zip_err(path, e))?.into_owned();
        let is_link =
            data.is_symlink() || data.unix_mode().is_some_and(|m| m & 0o170_000 == 0o120_000);
        if is_link {
            return Err(refuse(&name, UnsafeReason::Link));
        }
        if data.encrypted() {
            return Err(refuse(&name, UnsafeReason::Encrypted));
        }
        let method = data.compression();
        if !matches!(method, CompressionMethod::Stored | CompressionMethod::Deflated) {
            #[allow(deprecated)]
            let number = method.to_u16();
            return Err(refuse(&name, UnsafeReason::UnsupportedCompression(number)));
        }
        let is_dir = data.is_dir();
        let mut parts = safe_components(&name).map_err(|reason| refuse(&name, reason))?;
        if let Some(top) = strip {
            match parts.first() {
                Some(first) if first.eq_ignore_ascii_case(top) => {
                    parts.remove(0);
                }
                _ => {
                    return Err(SdkError::NotRecognised {
                        path: path.to_path_buf(),
                        reason: format!("entry `{name}` lies outside the `{top}` folder"),
                    });
                }
            }
        }
        let size = data.size();
        checker.add(&name, &parts, is_dir, size)?;
        entries.push(Entry { index, name, parts, is_dir, size });
    }
    Ok(entries)
}

/// Checks shared by archives and folders: no two entries landing on the same path, the size
/// caps.
pub(crate) struct Checker<'a> {
    origin: &'a Path,
    /// Whether the entries' first components land directly in the SDK home.
    top_level: bool,
    seen: HashMap<String, String>,
    total: u64,
}

/// Names starting with this (ignoring case) are reserved for this module's own files in the
/// SDK home: staging folders, their lock files and ownership markers, backups, write probes.
pub(crate) const RESERVED_PREFIX: &str = ".se-mcp-";

/// Whether `name` starts with [`RESERVED_PREFIX`], ignoring ASCII case.
pub(crate) fn is_reserved(name: &str) -> bool {
    name.get(..RESERVED_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(RESERVED_PREFIX))
}

impl<'a> Checker<'a> {
    /// A checker for the entries of `origin`; `top_level` when the entries' first components
    /// become names directly in the SDK home, which then may not use [`RESERVED_PREFIX`].
    pub(crate) fn new(origin: &'a Path, top_level: bool) -> Self {
        Self { origin, top_level, seen: HashMap::new(), total: 0 }
    }

    /// Record one entry, refusing a collision or a size over the caps.
    pub(crate) fn add(
        &mut self,
        name: &str,
        parts: &[String],
        is_dir: bool,
        size: u64,
    ) -> Result<(), SdkError> {
        if parts.is_empty() {
            if is_dir {
                return Ok(());
            }
            return Err(SdkError::UnsafeEntry {
                path: self.origin.to_path_buf(),
                entry: name.to_owned(),
                reason: UnsafeReason::InvalidName,
            });
        }
        if self.top_level && parts.first().is_some_and(|first| is_reserved(first)) {
            return Err(SdkError::UnsafeEntry {
                path: self.origin.to_path_buf(),
                entry: name.to_owned(),
                reason: UnsafeReason::ReservedName,
            });
        }
        let key = parts.join("/").to_ascii_lowercase();
        if let Some(previous) = self.seen.insert(key, name.to_owned()) {
            let reason = if previous == name {
                UnsafeReason::Duplicate
            } else {
                UnsafeReason::CaseCollision
            };
            return Err(SdkError::UnsafeEntry {
                path: self.origin.to_path_buf(),
                entry: name.to_owned(),
                reason,
            });
        }
        if size > MAX_ENTRY_BYTES {
            return Err(SdkError::EntryTooLarge {
                path: self.origin.to_path_buf(),
                entry: name.to_owned(),
                size,
                limit: MAX_ENTRY_BYTES,
            });
        }
        self.total = self.total.saturating_add(size);
        if self.total > MAX_TOTAL_BYTES {
            return Err(SdkError::TotalTooLarge {
                path: self.origin.to_path_buf(),
                size: self.total,
                limit: MAX_TOTAL_BYTES,
            });
        }
        Ok(())
    }
}

/// Windows device names, refused as a component with or without an extension.
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Split an entry name into components safe to join below a target folder, or say why not.
///
/// Both `/` and `\` separate components (archives made on Windows may use either). Refused:
/// a leading separator, any `:` (drive prefixes and alternate data streams), `..`, control and
/// reserved characters, device names and components ending in a dot or space (Windows would
/// silently change them). Empty and `.` components are dropped.
pub(crate) fn safe_components(name: &str) -> Result<Vec<String>, UnsafeReason> {
    if name.starts_with(['/', '\\']) {
        return Err(UnsafeReason::Absolute);
    }
    if name.contains(':') {
        return Err(UnsafeReason::DrivePrefix);
    }
    let mut parts = Vec::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(UnsafeReason::ParentDir);
        }
        if part.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
            || part.ends_with(['.', ' '])
        {
            return Err(UnsafeReason::InvalidName);
        }
        let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_lowercase();
        if DEVICE_NAMES.contains(&stem.as_str()) {
            return Err(UnsafeReason::InvalidName);
        }
        parts.push(part.to_owned());
    }
    Ok(parts)
}
