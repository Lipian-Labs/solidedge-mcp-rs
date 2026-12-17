// SPDX-License-Identifier: MIT OR Apache-2.0
//! Decompiling the SDK's compiled help file into a cached folder of HTML pages and a contents
//! file, which [`crate::help::list_pages`] and [`crate::help::read_toc`] read.
//!
//! The decompiler is the `hh.exe` that ships with Windows, run as `hh.exe -decompile <out> <chm>`.
//! What it does, observed on Windows 11 with the real SDK help file (tens of thousands of pages):
//!
//! - It blocks until it is done (tens of seconds for the real file) and then exits.
//! - Its exit status is 0 whether it worked or not: a missing file, a file that is not compiled
//!   help, or a path it cannot handle all exit 0 at once with nothing written. Only the output
//!   tells success from failure, so an output without pages or without a contents (`.hhc`) file
//!   is [`SdkError::DecompileEmpty`].
//! - It fails silently on any path containing a space (the help file's or the output folder's,
//!   e.g. anything under `C:\Program Files`) and on paths written with forward slashes.
//! - It creates the output folder when missing, and accepts relative paths, resolved against its
//!   working folder even when that folder's own path contains spaces. No window was seen and none
//!   blocked: a bad input returns within a fraction of a second.
//!
//! - It cannot write a file whose full path is longer than [`HH_MAX_PATH_CHARS`] characters
//!   (the classic 260-character Windows limit, less the terminator and one more): such pages are
//!   silently left out while the rest is written, and the exit status is still 0. Measured with
//!   the real help file decompiled into folders whose path was 150, 170 and 190 characters long:
//!   exactly the pages whose full path would reach 258 characters or more were missing (1, 37
//!   and 1,059 of them); the longest path written was 257 characters each time.
//! - Nothing else made it lose pages: three runs one after another and three at once (into three
//!   folders, through this module) all wrote the full set, no `hh.exe` process outlived the run,
//!   and the file count did not change in the ten seconds after it exited.
//!
//! So every decompile is checked before it is published: every page the help file's own
//! directory lists ([`super::chm::listed_pages`]) must be in the output. A short output is never
//! cached; it is retried (up to [`DECOMPILE_RETRIES`] times) unless the missing pages are exactly
//! those whose path is too long, which no retry can fix, and otherwise fails with
//! [`SdkError::IncompleteDecompile`]. The staging folder `hh.exe` writes into has a short name to
//! leave the pages as much of the path budget as possible.
//!
//! So the help file is first copied into the (fresh, empty) output folder under a fixed name
//! without spaces, `hh.exe` runs there with the arguments `-decompile . <that name>` as separate
//! arguments (no shell), the copy is deleted afterwards, and the run is bounded by
//! [`DECOMPILE_TIMEOUT`] (killed when it runs over). The copy also keeps `hh.exe` away from a
//! read-only installation folder. `hh.exe` is taken from the Windows folder (`%SystemRoot%`,
//! else `%windir%`), never from `PATH` or the current folder, and only when that folder is an
//! absolute path and the tool is a regular file directly inside it. The environment is still
//! trusted to name the right Windows folder: a process that can set `SystemRoot` for this one
//! can already run what it likes as the same user, so that is the residual trust.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::chm::listed_pages;
use super::layout::has_extension;
use super::{SdkError, unique_path};
use crate::help::list_pages;

/// How long `hh.exe` may run before it is killed (10 minutes; the real help file takes well under
/// a minute).
pub const DECOMPILE_TIMEOUT: Duration = Duration::from_secs(600);

/// Largest help file decompiled, in bytes (1 GiB; the real one is well under a tenth of that).
pub const MAX_HELP_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// The file written last into a cache folder to mark it complete. Its first line is
/// [`CACHE_FORMAT`]; a folder whose marker says anything else (written by an older version, which
/// did not check completeness) is treated as incomplete and rebuilt. It also records the help
/// file's canonical path (`source <path>`): the cache key is only size and modified time, so a
/// different help file with the same size and time, or the same file moved, does not reuse it
/// but is decompiled again.
pub const CACHE_MARKER: &str = ".se-mcp-complete";

/// The first line of a [`CACHE_MARKER`] this version writes and accepts.
pub const CACHE_FORMAT: &str = "se-mcp help cache 2 (checked against the help file's directory)";

/// How often a decompile that came out short is tried again before giving up.
pub const DECOMPILE_RETRIES: usize = 2;

/// The longest full path, in characters, `hh.exe` writes a file to (measured; see the module
/// documentation). Pages whose path would be longer are left out by `hh.exe`.
pub const HH_MAX_PATH_CHARS: usize = 257;

/// The prefix of the staging folder a decompile writes into: short, so the pages' full paths stay
/// within [`HH_MAX_PATH_CHARS`] for as long a cache root as possible.
const STAGING_PREFIX: &str = "~";

/// The marker line naming the help file a cache was made from.
fn source_line(chm: &Path) -> String {
    let path = fs::canonicalize(chm)
        .or_else(|_| std::path::absolute(chm))
        .unwrap_or_else(|_| chm.to_path_buf());
    format!("source {}", path.display())
}

/// Whether `dir` is a published cache folder of this version made from `chm`: its
/// [`CACHE_MARKER`] starts with [`CACHE_FORMAT`] and names `chm` as its source.
fn is_complete(dir: &Path, chm: &Path) -> bool {
    let mut text = String::new();
    let read = fs::File::open(dir.join(CACHE_MARKER))
        .and_then(|file| file.take(64 * 1024).read_to_string(&mut text));
    let source = source_line(chm);
    read.is_ok()
        && text.lines().next() == Some(CACHE_FORMAT)
        && text.lines().any(|line| line == source)
}

/// The cached decompile of `chm` in `cache_root`, when a complete one of this version is there
/// (what [`decompile_help`] would return without running the decompiler).
#[must_use]
pub fn cached_decompile(chm: &Path, cache_root: &Path) -> Option<PathBuf> {
    let target = cache_root.join(cache_key(chm).ok()?);
    is_complete(&target, chm).then_some(target)
}

/// The cache folder name for a help file: `help-<size>-<seconds>-<nanoseconds>` from its size and
/// modified time, so an unchanged file maps to the same folder and a changed one to a new one.
///
/// # Errors
///
/// [`SdkError::Io`] when the file's metadata cannot be read.
pub fn cache_key(chm: &Path) -> Result<String, SdkError> {
    let meta = fs::metadata(chm).map_err(|e| SdkError::io(chm, e))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .unwrap_or(Duration::ZERO);
    Ok(format!("help-{}-{}-{:09}", meta.len(), modified.as_secs(), modified.subsec_nanos()))
}

/// The contents (`.hhc`) file directly in `dir`, the first by name when there are several.
#[must_use]
pub fn contents_file(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| has_extension(&e.file_name().to_string_lossy(), "hhc"))
        .map(|e| e.path())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Decompile `chm` into `cache_root\<key>` ([`cache_key`]) with `hh.exe`, or reuse that folder
/// when a previous run completed it. Returns the folder to hand to
/// [`crate::help::list_pages`]; [`contents_file`] finds the contents file in it.
///
/// Windows only: on other platforms this returns [`SdkError::Unsupported`] (use
/// [`decompile_help_with`] with another decompiler there).
///
/// # Errors
///
/// See [`decompile_help_with`]; also [`SdkError::HelpToolMissing`] when `hh.exe` is not in the
/// Windows folder, [`SdkError::DecompileFailed`] for a failure exit status and
/// [`SdkError::DecompileTimeout`] when it runs over [`DECOMPILE_TIMEOUT`].
pub fn decompile_help(chm: &Path, cache_root: &Path) -> Result<PathBuf, SdkError> {
    #[cfg(windows)]
    {
        decompile_help_with(chm, cache_root, hh::decompile)
    }
    #[cfg(not(windows))]
    {
        let _ = (chm, cache_root);
        Err(SdkError::Unsupported { what: "decompiling the help file with hh.exe" })
    }
}

/// [`decompile_help`] with the decompiler injected: `decompile(chm, out)` must fill the existing,
/// empty folder `out` with the pages and the contents file.
///
/// Calls for the same cache folder are serialised by an exclusive lock on `cache_root\<key>.lock`
/// ([`std::fs::File::lock`]), held across the cache check, the removal of an incomplete folder and
/// the publication, so concurrent callers (threads or processes) run the decompiler once and get
/// the same folder. The lock file stays in the cache root; deleting it could let two callers lock
/// different files. Waiting for the lock waits for the other caller's decompile.
///
/// The help file's size and modified time (its [`cache_key`]) are read again once the lock is
/// held and again just before publication; if they changed, nothing is published, the staging
/// output is removed and [`SdkError::SourceChanged`] is returned. The caller may simply call
/// again: retrying here could chase a file that is still being written.
///
/// A complete folder holds [`CACHE_MARKER`]. The decompiler writes into a fresh staging folder,
/// which is checked (at least one page and a contents file, and every page the help file's
/// directory lists), gets the marker, and is then renamed into place, so a published folder is
/// complete the moment it appears. A complete folder is returned without running the decompiler;
/// a folder without a marker of this version (left by an older version or a damaged cache) is
/// removed and rebuilt; a failed run leaves no folder behind. A short output is retried up to
/// [`DECOMPILE_RETRIES`] times, each in a fresh staging folder, unless every missing page's path
/// is over [`HH_MAX_PATH_CHARS`] (no retry can fix that).
///
/// # Errors
///
/// [`SdkError::Io`] when the help file or the cache cannot be read or written,
/// [`SdkError::NotRecognised`] when the help file is not a regular file,
/// [`SdkError::EntryTooLarge`] when it is over [`MAX_HELP_FILE_BYTES`],
/// [`SdkError::CacheLock`] when the lock file cannot be created or locked (nothing is decompiled
/// then), [`SdkError::DecompileEmpty`] when the output lacks pages or a contents file,
/// [`SdkError::NotRecognised`] when the help file's directory cannot be read,
/// [`SdkError::IncompleteDecompile`] when pages it lists are still missing after the retries,
/// and whatever the decompiler returns.
pub fn decompile_help_with(
    chm: &Path,
    cache_root: &Path,
    decompile: impl FnMut(&Path, &Path) -> Result<(), SdkError>,
) -> Result<PathBuf, SdkError> {
    let meta = fs::metadata(chm).map_err(|e| SdkError::io(chm, e))?;
    if !meta.is_file() {
        return Err(SdkError::NotRecognised {
            path: chm.to_path_buf(),
            reason: "it is not a regular file".to_owned(),
        });
    }
    if meta.len() > MAX_HELP_FILE_BYTES {
        return Err(SdkError::EntryTooLarge {
            path: chm.to_path_buf(),
            entry: chm.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size: meta.len(),
            limit: MAX_HELP_FILE_BYTES,
        });
    }
    let key = cache_key(chm)?;
    fs::create_dir_all(cache_root).map_err(|e| SdkError::io(cache_root, e))?;
    let lock_path = cache_root.join(format!("{key}.lock"));
    let lock_error = |source| SdkError::CacheLock { path: lock_path.clone(), source };
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(lock_error)?;
    lock.lock().map_err(lock_error)?;
    let result = build_locked(chm, cache_root, &key, decompile);
    drop(lock);
    result
}

/// The part of [`decompile_help_with`] that runs under the cache lock.
fn build_locked(
    chm: &Path,
    cache_root: &Path,
    key: &str,
    mut decompile: impl FnMut(&Path, &Path) -> Result<(), SdkError>,
) -> Result<PathBuf, SdkError> {
    // The key came from the help file before the lock was held: it may have changed since.
    let unchanged = || -> Result<(), SdkError> {
        if cache_key(chm)? == key {
            Ok(())
        } else {
            Err(SdkError::SourceChanged { path: chm.to_path_buf() })
        }
    };
    unchanged()?;
    let target = cache_root.join(key);
    if is_complete(&target, chm) {
        return Ok(target);
    }
    remove_any(&target)?;
    let mut attempt = 0usize;
    loop {
        let staging = unique_path(cache_root, STAGING_PREFIX);
        fs::create_dir(&staging).map_err(|e| SdkError::io(&staging, e))?;
        let built = decompile(chm, &staging).and_then(|()| {
            let pages = list_pages(&staging).map_err(|source| SdkError::Help { source })?;
            if pages.is_empty() || contents_file(&staging).is_none() {
                // The help file lists pages: a missing page means a short run, which is retried
                // like any other. Either way an output without pages or contents is never cached.
                if listed_pages(chm).is_ok_and(|listed| !listed.is_empty()) {
                    check_complete(chm, &staging)?;
                }
                return Err(SdkError::DecompileEmpty { chm: chm.to_path_buf() });
            }
            // Changed while the decompiler ran: the output may be from another version.
            unchanged()?;
            let expected = check_complete(chm, &staging)?;
            let marker = staging.join(CACHE_MARKER);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
                .map_err(|e| SdkError::io(&marker, e))?;
            let source = source_line(chm);
            file.write_all(
                format!("{CACHE_FORMAT}\n{key}\n{expected} pages\n{source}\n").as_bytes(),
            )
            .and_then(|()| file.sync_all())
            .map_err(|e| SdkError::io(&marker, e))?;
            // And once more after the check, which read the file again.
            unchanged()
        });
        let published = built
            .and_then(|()| fs::rename(&staging, &target).map_err(|e| SdkError::io(&target, e)));
        let Err(err) = published else {
            return Ok(target);
        };
        let _ = fs::remove_dir_all(&staging);
        let retry = matches!(err, SdkError::IncompleteDecompile { path_limit: false, .. })
            && attempt < DECOMPILE_RETRIES;
        if !retry {
            return Err(err);
        }
        attempt = attempt.saturating_add(1);
    }
}

/// Check that every page the help file's directory lists is in `out` (names compared ignoring
/// case, as the file system does). Returns how many pages it lists. Path lengths are measured on
/// the names as listed (lowercasing can change their UTF-16 length).
fn check_complete(chm: &Path, out: &Path) -> Result<usize, SdkError> {
    let expected: BTreeMap<String, String> =
        listed_pages(chm)?.into_iter().map(|name| (name.to_lowercase(), name)).collect();
    let mut present = BTreeSet::new();
    for entry in fs::read_dir(out).map_err(|e| SdkError::io(out, e))? {
        let entry = entry.map_err(|e| SdkError::io(out, e))?;
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            present.insert(entry.file_name().to_string_lossy().to_lowercase());
        }
    }
    let missing: Vec<&String> =
        expected.iter().filter(|(key, _)| !present.contains(*key)).map(|(_, name)| name).collect();
    if missing.is_empty() {
        return Ok(expected.len());
    }
    // The folder's own path length, in the UTF-16 units Windows counts.
    let folder = std::path::absolute(out).unwrap_or_else(|_| out.to_path_buf());
    let folder_chars = folder.to_string_lossy().encode_utf16().count();
    let full = |folder: usize, name: &str| {
        folder.saturating_add(1).saturating_add(name.encode_utf16().count())
    };
    // The shortest folder a decompile can write into: this staging folder in a drive root.
    let staging = out.file_name().map_or(0, |n| n.to_string_lossy().encode_utf16().count());
    let shortest = "C:\\".len().saturating_add(staging);
    Err(SdkError::IncompleteDecompile {
        chm: chm.to_path_buf(),
        expected: expected.len(),
        found: expected.len().saturating_sub(missing.len()),
        path_limit: missing.iter().all(|name| full(folder_chars, name) > HH_MAX_PATH_CHARS),
        names_too_long: missing.iter().any(|name| full(shortest, name) > HH_MAX_PATH_CHARS),
    })
}

/// Remove `path` if it exists (a folder with its contents, or a file or link itself; links are
/// not followed).
fn remove_any(path: &Path) -> Result<(), SdkError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path).map_err(|e| SdkError::io(path, e)),
        Ok(_) => fs::remove_file(path)
            .or_else(|_| fs::remove_dir(path))
            .map_err(|e| SdkError::io(path, e)),
        Err(_) => Ok(()),
    }
}

#[cfg(windows)]
mod hh {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{DECOMPILE_TIMEOUT, SdkError};

    /// The name the help file is copied to inside the output folder: no spaces, no separators.
    const INPUT_NAME: &str = "se-mcp-input.chm";

    /// `hh.exe` in the Windows folder named by `%SystemRoot%` (else `%windir%`). That folder must be
    /// an absolute path, and the tool must be a regular file (not a link) directly inside it, also
    /// after resolving links in the folder's own path.
    fn tool() -> Result<PathBuf, SdkError> {
        let missing = |path: PathBuf| Err(SdkError::HelpToolMissing { path });
        let Some(windows) = env::var_os("SystemRoot").or_else(|| env::var_os("windir")) else {
            return missing(PathBuf::from(r"%SystemRoot%\hh.exe"));
        };
        let windows = PathBuf::from(windows);
        let path = windows.join("hh.exe");
        if !windows.is_absolute() {
            return missing(path);
        }
        let is_regular = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file());
        let (Ok(real_windows), Ok(real_path)) =
            (fs::canonicalize(&windows), fs::canonicalize(&path))
        else {
            return missing(path);
        };
        if !is_regular || real_path.parent() != Some(real_windows.as_path()) {
            return missing(path);
        }
        Ok(path)
    }

    /// Decompile `chm` into the existing, empty folder `out` (see the module documentation).
    pub(super) fn decompile(chm: &Path, out: &Path) -> Result<(), SdkError> {
        let tool = tool()?;
        let input = out.join(INPUT_NAME);
        fs::copy(chm, &input).map_err(|e| SdkError::io(&input, e))?;
        let result = run(&tool, chm, out);
        let _ = fs::remove_file(&input);
        result
    }

    fn run(tool: &Path, chm: &Path, out: &Path) -> Result<(), SdkError> {
        let mut child = Command::new(tool)
            .args(["-decompile", ".", INPUT_NAME])
            .current_dir(out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| SdkError::io(tool, e))?;
        let deadline = Instant::now().checked_add(DECOMPILE_TIMEOUT);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => {
                    return Err(SdkError::DecompileFailed {
                        chm: chm.to_path_buf(),
                        status: status.to_string(),
                    });
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(SdkError::io(tool, e));
                }
            }
            if deadline.is_none_or(|d| Instant::now() >= d) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(SdkError::DecompileTimeout {
                    chm: chm.to_path_buf(),
                    seconds: DECOMPILE_TIMEOUT.as_secs(),
                });
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}
