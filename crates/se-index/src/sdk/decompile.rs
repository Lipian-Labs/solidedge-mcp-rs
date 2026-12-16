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
//! So the help file is first copied into the (fresh, empty) output folder under a fixed name
//! without spaces, `hh.exe` runs there with the arguments `-decompile . <that name>` as separate
//! arguments (no shell), the copy is deleted afterwards, and the run is bounded by
//! [`DECOMPILE_TIMEOUT`] (killed when it runs over). The copy also keeps `hh.exe` away from a
//! read-only installation folder. `hh.exe` is taken from the Windows folder (`%SystemRoot%`,
//! else `%windir%`), never from `PATH` or the current folder, and only when that folder is an
//! absolute path and the tool is a regular file directly inside it. The environment is still
//! trusted to name the right Windows folder: a process that can set `SystemRoot` for this one
//! can already run what it likes as the same user, so that is the residual trust.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::layout::has_extension;
use super::{SdkError, unique_path};
use crate::help::list_pages;

/// How long `hh.exe` may run before it is killed (10 minutes; the real help file takes well under
/// a minute).
pub const DECOMPILE_TIMEOUT: Duration = Duration::from_secs(600);

/// Largest help file decompiled, in bytes (1 GiB; the real one is well under a tenth of that).
pub const MAX_HELP_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// The file written last into a cache folder to mark it complete.
pub const CACHE_MARKER: &str = ".se-mcp-complete";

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
/// which is checked (at least one page and a contents file), gets the marker, and is then renamed
/// into place, so a published folder is complete the moment it appears. A complete folder is
/// returned without running the decompiler; a folder without the marker (left by an older version
/// or a damaged cache) is removed and rebuilt; a failed run leaves no folder behind.
///
/// # Errors
///
/// [`SdkError::Io`] when the help file or the cache cannot be read or written,
/// [`SdkError::NotRecognised`] when the help file is not a regular file,
/// [`SdkError::EntryTooLarge`] when it is over [`MAX_HELP_FILE_BYTES`],
/// [`SdkError::CacheLock`] when the lock file cannot be created or locked (nothing is decompiled
/// then), [`SdkError::DecompileEmpty`] when the output lacks pages or a contents file, and
/// whatever the decompiler returns.
pub fn decompile_help_with(
    chm: &Path,
    cache_root: &Path,
    decompile: impl FnOnce(&Path, &Path) -> Result<(), SdkError>,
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
    decompile: impl FnOnce(&Path, &Path) -> Result<(), SdkError>,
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
    if target.join(CACHE_MARKER).is_file() {
        return Ok(target);
    }
    remove_any(&target)?;
    let staging = unique_path(cache_root, &format!("{key}.partial"));
    fs::create_dir(&staging).map_err(|e| SdkError::io(&staging, e))?;
    let built = decompile(chm, &staging).and_then(|()| {
        let pages = list_pages(&staging).map_err(|source| SdkError::Help { source })?;
        if pages.is_empty() || contents_file(&staging).is_none() {
            return Err(SdkError::DecompileEmpty { chm: chm.to_path_buf() });
        }
        let marker = staging.join(CACHE_MARKER);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .map_err(|e| SdkError::io(&marker, e))?;
        file.write_all(format!("complete decompile of {key}\n").as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| SdkError::io(&marker, e))?;
        // Changed while the decompiler ran: the output may be from another version.
        unchanged()
    });
    let published =
        built.and_then(|()| fs::rename(&staging, &target).map_err(|e| SdkError::io(&target, e)));
    if let Err(err) = published {
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }
    Ok(target)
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
