// SPDX-License-Identifier: MIT OR Apache-2.0
//! The optional Solid Edge SDK: where it lives, which parts are there, how to set it up from the
//! archives a user downloaded, and how to turn its compiled help into pages [`crate::help`] reads.
//!
//! The API index is built from the installed type libraries; the SDK only enriches it. Siemens
//! publishes it as two separate downloads that this project never fetches or redistributes:
//!
//! - the SDK archive, a zip whose single top-level folder `SDK` holds the compiled help file
//!   `sesdk.chm`, `API_Samples` (with `Samples\cs` and `Samples\vb`), `Advanced` and a readme;
//! - the sample-programs archive, a zip of many project folders with no single root.
//!
//! Both belong in one SDK home, conventionally `<install root>\SDK`, laid out as `sesdk.chm`,
//! `API_Samples`, `Advanced` and `Sample_Programs` (the sample-programs archive extracted there).
//!
//! - [`SdkHome::locate`] picks the SDK home: an explicit path, else `<install root>\SDK`, else a
//!   per-user fallback folder that exists. [`SdkHome::inspect`] reports each [`SdkPart`] as found
//!   or missing, and [`SdkStatus::lines`] words that for the user.
//! - [`identify_source`] recognises an archive, folder or help file by its structure, reading only
//!   an archive's central directory. [`install_sources`] unpacks or copies them into the home,
//!   part by part, through a staging folder; [`choose_home`] picks a writable home.
//! - [`decompile_help`] turns `sesdk.chm` into a cached folder of HTML pages and a contents file
//!   (Windows only, through the system's `hh.exe`), checked against the help file's own
//!   directory of pages ([`listed_pages`]) before it is cached.
//! - [`sample_roots`] lists the sample folders to index; [`crate::help::read_sample_programs`]
//!   reads the `Sample_Programs` layout.
//!
//! Everything a user or an AI client points at is treated as hostile: archive entries that are
//! absolute, carry a drive prefix, climb out with `..`, are links, collide by case or exceed the
//! caps ([`MAX_ARCHIVE_ENTRIES`], [`MAX_ENTRY_BYTES`], [`MAX_TOTAL_BYTES`]) refuse the whole source
//! before anything is moved into the home, and writes happen only below the chosen home.

mod archive;
mod chm;
mod decompile;
mod eocd;
mod install;
mod layout;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::help::HelpError;

pub use archive::{SourceKind, identify_source};
pub use chm::{MAX_DIRECTORY_BYTES, MAX_DIRECTORY_ENTRIES, listed_files, listed_pages};
pub use decompile::{
    CACHE_FORMAT, CACHE_MARKER, DECOMPILE_RETRIES, DECOMPILE_TIMEOUT, HH_MAX_PATH_CHARS,
    MAX_HELP_FILE_BYTES, cache_key, cached_decompile, contents_file, decompile_help,
    decompile_help_with,
};
pub use install::{
    HomeChoice, HomeReason, INSTALL_LOCK, InstallOptions, InstallReport, PlacedPart,
    STALE_STAGING_AGE, SkippedPart, SourceReport, choose_home, choose_home_with, install_sources,
};
pub use layout::{
    PartStatus, SampleRoot, SampleRootKind, SdkHome, SdkLocation, SdkPart, SdkSource, SdkStatus,
    sample_roots,
};

/// Most entries (files and folders) accepted from one archive or source folder. The real
/// downloads hold well under a thousand each.
pub const MAX_ARCHIVE_ENTRIES: usize = 50_000;

/// Largest single file accepted from an archive or source folder, uncompressed (1 GiB). The
/// largest real file, the compiled help, is well under a tenth of that.
pub const MAX_ENTRY_BYTES: u64 = 1024 * 1024 * 1024;

/// Largest total accepted from one archive or source folder, uncompressed (8 GiB). The real
/// downloads unpack to a few hundred megabytes together.
pub const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// Largest central directory accepted from one archive, in bytes (64 MiB), checked from the
/// archive's end record before the directory is parsed. The real downloads' directories are well
/// under a megabyte.
pub const MAX_CENTRAL_DIRECTORY_BYTES: u64 = 64 * 1024 * 1024;

/// Why an archive entry or a file in a source folder was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsafeReason {
    /// The name starts at a root (`/x`, `\x`).
    Absolute,
    /// The name carries a drive or stream prefix (`C:x`, `x:stream`).
    DrivePrefix,
    /// A `..` component.
    ParentDir,
    /// A link (a symbolic link entry, or a link or junction in a source folder).
    Link,
    /// Neither a regular file nor a folder (a pipe, socket or device in a source folder).
    SpecialFile,
    /// A name this module reserves for its own files in the SDK home (starting with `.se-mcp-`).
    ReservedName,
    /// A name Windows cannot hold as is: empty after normalising, a control character, a reserved
    /// character or device name, or a component ending in a dot or space.
    InvalidName,
    /// The same name appears twice.
    Duplicate,
    /// Two names differ only by letter case, so they would land on the same file on Windows.
    CaseCollision,
    /// The entry is encrypted.
    Encrypted,
    /// A compression method other than stored or deflate (its zip method number).
    UnsupportedCompression(u16),
}

impl fmt::Display for UnsafeReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absolute => f.write_str("absolute path"),
            Self::DrivePrefix => f.write_str("drive or stream prefix"),
            Self::ParentDir => f.write_str("`..` component"),
            Self::Link => f.write_str("link"),
            Self::SpecialFile => f.write_str("not a regular file or folder"),
            Self::ReservedName => f.write_str("name reserved for the SDK setup's own files"),
            Self::InvalidName => f.write_str("name not valid on Windows"),
            Self::Duplicate => f.write_str("duplicate name"),
            Self::CaseCollision => f.write_str("name differs from another only by case"),
            Self::Encrypted => f.write_str("encrypted entry"),
            Self::UnsupportedCompression(method) => {
                write!(f, "unsupported compression method {method}")
            }
        }
    }
}

/// An error locating, setting up or decompiling the SDK.
#[derive(Debug)]
pub enum SdkError {
    /// A file or folder could not be read or written.
    Io {
        /// The path involved.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The zip archive could not be read.
    Archive {
        /// The archive.
        path: PathBuf,
        /// The cause, from the zip reader.
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },
    /// The source is not something the SDK setup knows; the reason says what was expected.
    NotRecognised {
        /// The source.
        path: PathBuf,
        /// What was found and what was expected.
        reason: String,
    },
    /// An entry was refused; the whole source is refused with it.
    UnsafeEntry {
        /// The archive or source folder.
        path: PathBuf,
        /// The entry name as stored.
        entry: String,
        /// Why.
        reason: UnsafeReason,
    },
    /// The source holds more entries than [`MAX_ARCHIVE_ENTRIES`].
    TooManyEntries {
        /// The archive or source folder.
        path: PathBuf,
        /// Entries counted (at least `limit + 1` when counting stopped early).
        count: usize,
        /// The cap.
        limit: usize,
    },
    /// The archive's structure cannot be read one way only: more than one end record, bytes after
    /// it, data before the archive, or the zip reader opened a different record than the one
    /// checked. Refused rather than guessed.
    ArchiveLayout {
        /// The archive.
        path: PathBuf,
        /// What was found.
        reason: String,
    },
    /// The help file changed (size or modified time) while waiting for the cache lock or while it
    /// was being decompiled; nothing was published. Try again.
    SourceChanged {
        /// The help file.
        path: PathBuf,
    },
    /// The archive's end record declares a central directory larger than
    /// [`MAX_CENTRAL_DIRECTORY_BYTES`]; it was not parsed.
    CentralDirectoryTooLarge {
        /// The archive.
        path: PathBuf,
        /// The declared size in bytes.
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
    /// One entry is larger than [`MAX_ENTRY_BYTES`].
    EntryTooLarge {
        /// The archive or source folder.
        path: PathBuf,
        /// The entry name.
        entry: String,
        /// Its size in bytes (at least `limit + 1` when it was cut off while streaming).
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
    /// The entries add up to more than [`MAX_TOTAL_BYTES`].
    TotalTooLarge {
        /// The archive or source folder.
        path: PathBuf,
        /// The total in bytes (at least `limit + 1` when streaming stopped early).
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
    /// An entry produced more bytes than its header declared.
    SizeMismatch {
        /// The archive or source folder.
        path: PathBuf,
        /// The entry name.
        entry: String,
        /// The size the header declared.
        declared: u64,
    },
    /// The source and the SDK home overlap, so copying one into the other is refused.
    Overlap {
        /// The source.
        source_path: PathBuf,
        /// The SDK home.
        home: PathBuf,
    },
    /// A folder on the way to a destination is a link, a junction or a file, or the SDK home's
    /// path climbs out (`..`) of a folder that does not exist yet; nothing is written there.
    UnsafeDestination {
        /// The path that is not a plain folder.
        path: PathBuf,
    },
    /// Replacing a part failed and putting the original back failed too. The original is kept
    /// at `backup`, untouched; move it back by hand.
    RestoreFailed {
        /// Where the original part was (and should be again).
        part: PathBuf,
        /// Where the original part now is.
        backup: PathBuf,
        /// Why moving the new part into place failed.
        cause: io::Error,
        /// Why moving the original back failed.
        restore: io::Error,
    },
    /// The lock file serialising work on one help cache folder could not be created or locked.
    CacheLock {
        /// The lock file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// The lock file serialising installs into one SDK home could not be created or locked.
    /// Carried once, by [`InstallReport::home_error`], with the original cause.
    HomeLock {
        /// The lock file (or the home, when it could not be created).
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// A source was not installed because its SDK home could not be locked; the cause is in
    /// [`InstallReport::home_error`] (an I/O error cannot be copied into every source).
    HomeUnavailable {
        /// The lock file (or the home, when it could not be created).
        path: PathBuf,
    },
    /// The help decompiler `hh.exe` is not in the Windows folder.
    HelpToolMissing {
        /// Where it was looked for.
        path: PathBuf,
    },
    /// The help decompiler exited with a failure status.
    DecompileFailed {
        /// The help file.
        chm: PathBuf,
        /// The exit status as reported by the system.
        status: String,
    },
    /// The help decompiler did not finish within [`DECOMPILE_TIMEOUT`]; it was killed.
    DecompileTimeout {
        /// The help file.
        chm: PathBuf,
        /// The timeout in seconds.
        seconds: u64,
    },
    /// The help decompiler produced no pages or no contents file: the help file is damaged, not
    /// a compiled help file, or its path was refused.
    DecompileEmpty {
        /// The help file.
        chm: PathBuf,
    },
    /// The decompiled output lacks pages the help file's directory lists, after the retries (or
    /// at once when path length alone explains it).
    IncompleteDecompile {
        /// The help file.
        chm: PathBuf,
        /// How many pages the help file lists.
        expected: usize,
        /// How many of them were written.
        found: usize,
        /// Every missing page's full path would be longer than [`HH_MAX_PATH_CHARS`]: no retry
        /// can fix that.
        path_limit: bool,
        /// With `path_limit`: some missing page's name alone is too long to fit under any folder
        /// (even a staging folder directly in a drive root), so a shorter help cache path cannot
        /// help either. Without it, a shorter help cache path fixes the decompile.
        names_too_long: bool,
    },
    /// Decompiled help pages could not be listed.
    Help {
        /// The cause.
        source: HelpError,
    },
    /// The operation needs Windows.
    Unsupported {
        /// What was asked for.
        what: &'static str,
    },
}

impl SdkError {
    fn io(path: &Path, source: io::Error) -> Self {
        Self::Io { path: path.to_path_buf(), source }
    }
}

impl fmt::Display for SdkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Archive { path, source } => {
                write!(f, "cannot read the zip archive {}: {source}", path.display())
            }
            Self::NotRecognised { path, reason } => {
                write!(f, "{} is not a Solid Edge SDK source: {reason}", path.display())
            }
            Self::UnsafeEntry { path, entry, reason } => {
                write!(f, "{} refused: entry `{entry}`: {reason}", path.display())
            }
            Self::TooManyEntries { path, count, limit } => {
                write!(f, "{} refused: {count} entries, over the cap of {limit}", path.display())
            }
            Self::ArchiveLayout { path, reason } => {
                write!(f, "{} refused: {reason}", path.display())
            }
            Self::SourceChanged { path } => write!(
                f,
                "{} changed while it was being decompiled; nothing was cached, try again",
                path.display()
            ),
            Self::CentralDirectoryTooLarge { path, size, limit } => write!(
                f,
                "{} refused: its central directory is {size} bytes, over the {limit}-byte cap",
                path.display()
            ),
            Self::RestoreFailed { part, backup, cause, restore } => write!(
                f,
                "replacing {} failed ({cause}) and putting the original back failed ({restore}); \
                 the original is kept at {}",
                part.display(),
                backup.display()
            ),
            Self::CacheLock { path, source } => {
                write!(f, "cannot lock the help cache with {}: {source}", path.display())
            }
            Self::HomeLock { path, source } => {
                write!(f, "cannot lock the SDK home with {}: {source}", path.display())
            }
            Self::HomeUnavailable { path } => {
                write!(f, "not installed: the SDK home could not be locked with {}", path.display())
            }
            Self::EntryTooLarge { path, entry, size, limit } => write!(
                f,
                "{} refused: entry `{entry}` is {size} bytes, over the {limit}-byte cap",
                path.display()
            ),
            Self::TotalTooLarge { path, size, limit } => write!(
                f,
                "{} refused: {size} bytes uncompressed, over the {limit}-byte cap",
                path.display()
            ),
            Self::SizeMismatch { path, entry, declared } => write!(
                f,
                "{} refused: entry `{entry}` holds more than the {declared} bytes its header \
                 declares",
                path.display()
            ),
            Self::Overlap { source_path, home } => write!(
                f,
                "{} and the SDK home {} overlap; point at a copy outside the home",
                source_path.display(),
                home.display()
            ),
            Self::UnsafeDestination { path } => {
                write!(f, "{} is a link, junction or file, not a plain folder", path.display())
            }
            Self::HelpToolMissing { path } => {
                write!(f, "the Windows help tool is missing: {}", path.display())
            }
            Self::DecompileFailed { chm, status } => {
                write!(f, "decompiling {} failed: {status}", chm.display())
            }
            Self::DecompileTimeout { chm, seconds } => {
                write!(f, "decompiling {} did not finish within {seconds} s", chm.display())
            }
            Self::DecompileEmpty { chm } => write!(
                f,
                "decompiling {} produced no pages or no contents file; is it a compiled help file?",
                chm.display()
            ),
            Self::IncompleteDecompile {
                chm,
                expected,
                found,
                path_limit: true,
                names_too_long: false,
            } => write!(
                f,
                "decompiling {} wrote {found} of the {expected} pages it lists: the others' paths \
                 would be longer than the {HH_MAX_PATH_CHARS} characters hh.exe can write, so use \
                 a help cache folder with a shorter path",
                chm.display()
            ),
            Self::IncompleteDecompile {
                chm,
                expected,
                found,
                path_limit: true,
                names_too_long: true,
            } => write!(
                f,
                "decompiling {} wrote {found} of the {expected} pages it lists: the help file \
                 holds page names too long for hh.exe to write under any folder (its limit is \
                 {HH_MAX_PATH_CHARS} characters for the whole path), so a shorter help cache path \
                 cannot help",
                chm.display()
            ),
            Self::IncompleteDecompile { chm, expected, found, path_limit: false, .. } => write!(
                f,
                "decompiling {} wrote only {found} of the {expected} pages it lists, also when \
                 tried again",
                chm.display()
            ),
            Self::Help { source } => write!(f, "{source}"),
            Self::Unsupported { what } => write!(f, "{what} needs Windows"),
        }
    }
}

impl std::error::Error for SdkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Archive { source, .. } => Some(&**source),
            Self::Help { source } => Some(source),
            Self::RestoreFailed { restore, .. } => Some(restore),
            Self::CacheLock { source, .. } | Self::HomeLock { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// A path below `dir` that does not exist yet: `prefix-<pid>-<time>-<counter>`.
pub(crate) fn unique_path(dir: &Path, prefix: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{prefix}-{}-{nanos}-{n}", std::process::id()))
}
