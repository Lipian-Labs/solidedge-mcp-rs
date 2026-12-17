// SPDX-License-Identifier: MIT OR Apache-2.0
//! Setting up the SDK home from archives, folders or the help file, and choosing a writable home.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::archive::{Checker, classify, open, open_regular, plan, safe_components};
use super::layout::{
    HELP_FILE, Kind, SAMPLE_PROGRAMS, SDK_DIR, child, child_any, is_placeable_part,
    qualifies_as_part,
};
use super::{
    MAX_ARCHIVE_ENTRIES, MAX_TOTAL_BYTES, SdkError, SourceKind, UnsafeReason, unique_path,
};

/// How [`install_sources`] treats parts already in the home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InstallOptions {
    /// Replace a part that is already there. Without it the part is skipped and reported.
    pub replace: bool,
}

/// A part moved into the home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedPart {
    /// The file or folder name in the home.
    pub name: String,
    /// Where it now is.
    pub path: PathBuf,
    /// Whether it replaced an existing one.
    pub replaced: bool,
}

/// A part left out because the home already had it and replacing was not asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedPart {
    /// The file or folder name in the home.
    pub name: String,
    /// The existing part.
    pub existing: PathBuf,
}

/// What happened to one source.
#[derive(Debug)]
pub struct SourceReport {
    /// The source as given.
    pub source: PathBuf,
    /// What it was recognised as.
    pub kind: SourceKind,
    /// The parts placed in the home.
    pub placed: Vec<PlacedPart>,
    /// The parts left out because they were already there.
    pub skipped: Vec<SkippedPart>,
    /// The top-level entries of the source that are not SDK parts (a readme, a licence file,
    /// any other file or folder next to the parts), sorted: never written into the home, so a
    /// same-named entry already there is never replaced.
    pub ignored: Vec<String>,
    /// Why the source was refused or failed; the home is then as it was before this source
    /// (unless moving a later part failed after earlier parts were placed, which `placed` lists).
    pub error: Option<SdkError>,
}

/// What [`install_sources`] did, one report per source in the order given.
#[derive(Debug, Default)]
pub struct InstallReport {
    /// One report per source.
    pub sources: Vec<SourceReport>,
    /// Why the call could not work on the home at all (its lock could not be taken), also when
    /// no source was given (a cleanup-only call).
    pub home_error: Option<SdkError>,
}

impl InstallReport {
    /// Whether the home could be worked on and every source was set up without an error (parts
    /// skipped as present are fine).
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.home_error.is_none() && self.sources.iter().all(|s| s.error.is_none())
    }
}

/// How old a staging folder left in an SDK home must be before [`install_sources`] removes it
/// (one hour), when no running install holds its lock.
pub const STALE_STAGING_AGE: Duration = Duration::from_secs(60 * 60);

/// Name prefix of the staging folders (and their lock files) inside an SDK home.
const STAGING_PREFIX: &str = ".se-mcp-staging";
/// File inside every staging folder marking it as made by this module; stale-staging cleanup
/// removes only folders that hold it. Never moved into the home.
const OWNER_MARKER: &str = ".se-mcp-staging-owner";
/// Text of [`OWNER_MARKER`].
const OWNER_TEXT: &[u8] = b"staging folder of the se-index SDK setup\n";
/// Text of a staging folder's lock file; an orphaned lock file is removed only when it holds it.
const LOCK_TEXT: &[u8] = b"lock of an se-index SDK setup staging folder\n";

/// Whether the file at `path` holds exactly [`LOCK_TEXT`] (read at most one byte more).
fn is_our_lock(path: &Path) -> bool {
    let mut text = Vec::new();
    let read = File::open(path).and_then(|file| {
        file.take(u64::try_from(LOCK_TEXT.len()).unwrap_or(0).saturating_add(1))
            .read_to_end(&mut text)
    });
    read.is_ok() && text == LOCK_TEXT
}

/// Name prefix of the backup a replaced part is moved to while its replacement moves in.
const BACKUP_PREFIX: &str = ".se-mcp-backup";

/// Unpack or copy each source into the SDK home `home`, which is created when missing.
///
/// - The SDK archive or an SDK folder: the SDK parts in its `SDK` folder go into `home`
///   (`sesdk.chm`, `API_Samples`, `Advanced`, `Sample_Programs`, and `chm_extract` when it holds
///   help pages: extracted help, used when the help file cannot be decompiled). Every other
///   top-level entry (the readme, anything else next to the parts, a `chm_extract` without help
///   pages) is left out: it is never moved into the home (only a `chm_extract` is unpacked into
///   staging before it is checked), so a same-named entry in a home shared with other content is
///   never replaced, and its name is reported in [`SourceReport::ignored`]. It still counts
///   towards the entry and size caps.
/// - The sample-programs archive or folder: into `home\Sample_Programs`.
/// - A compiled help file: to `home\sesdk.chm`.
///
/// Only those parts are ever moved into the home or replaced there.
///
/// Each source is first unpacked into a staging folder inside `home` with every entry checked
/// (no absolute paths, drive prefixes, `..`, links, special files, duplicate or case-colliding
/// names, nothing over the caps, sizes enforced while streaming) and only then moved into place
/// part by part, so a refused or failed source leaves the home as it was. A part already in the
/// home is skipped unless `options.replace` is set; then the old part is moved to a backup next
/// to it, the new one moved in, and the backup deleted. If the new part cannot be moved in, the
/// backup is moved back; if that fails too, the backup is left where it is and
/// [`SdkError::RestoreFailed`] says where. A folder source that contains the home or lies inside
/// it is refused before anything is created. Nothing is written outside `home`.
///
/// Staging folders left behind by an install that crashed are removed first: only folders named
/// like this function's own staging folders, directly in `home`, older than
/// [`STALE_STAGING_AGE`] and whose lock no running install holds.
///
/// Installs into the same home are serialised: the whole call (stale-staging cleanup included)
/// runs holding an exclusive lock on `home\`[`INSTALL_LOCK`] ([`std::fs::File::lock`]), so two
/// overlapping installs never both see a part as absent and both move it in; the second waits
/// and then finds the part present. When the lock cannot be taken, the report carries the cause
/// ([`InstallReport::home_error`], [`SdkError::HomeLock`]) and every source fails with
/// [`SdkError::HomeUnavailable`]. The home and
/// its lock file stay once created, also when nothing was placed (an empty home may remain):
/// removing it could make an install that created the same home a moment later fail.
#[must_use]
pub fn install_sources(sources: &[PathBuf], home: &Path, options: InstallOptions) -> InstallReport {
    // The overlap check runs once, here: a source it refuses stays refused (a later recheck
    // never authorises writes made without the lock), and refused sources never create the home.
    let classified: Vec<Result<(SourceKind, Option<PathBuf>), SdkError>> = sources
        .iter()
        .map(|source| {
            let (kind, folder) = classify(source)?;
            if let (false, Some(folder)) = (matches!(kind, SourceKind::Unknown { .. }), &folder) {
                refuse_overlap(folder, home)?;
            }
            Ok((kind, folder))
        })
        .collect();
    let installable = classified
        .iter()
        .any(|c| matches!(c, Ok((kind, _)) if !matches!(kind, SourceKind::Unknown { .. })));
    // An existing home is locked even with nothing to install, for the stale-staging cleanup.
    let lock = if installable || home.is_dir() {
        match lock_home(home) {
            Ok(lock) => Some(lock),
            Err((path, err)) => return locked_out(sources, classified, &path, err),
        }
    } else {
        None
    };
    if lock.is_some() {
        remove_stale_staging(home, STALE_STAGING_AGE);
    }
    let mut report = InstallReport::default();
    for (source, classified) in sources.iter().zip(classified) {
        let kind = match &classified {
            Ok((kind, _)) => kind.clone(),
            Err(err) => SourceKind::Unknown { reason: err.to_string() },
        };
        let mut entry = SourceReport {
            source: source.clone(),
            kind,
            placed: Vec::new(),
            skipped: Vec::new(),
            ignored: Vec::new(),
            error: None,
        };
        let result = classified.and_then(|(kind, folder)| {
            install_one(source, &kind, folder.as_deref(), home, options, &mut entry)
        });
        if let Err(err) = result {
            entry.error = Some(err);
        }
        report.sources.push(entry);
    }
    // The home and its lock file stay, also when nothing was placed: removing a home another
    // install has just created (and is about to lock) would make that install fail.
    drop(lock);
    report
}

/// The lock file in an SDK home that serialises [`install_sources`] calls on that home. It stays
/// in the home (deleting it could let two installs lock different files); the reserved `.se-mcp-`
/// prefix keeps it from colliding with a part.
pub const INSTALL_LOCK: &str = ".se-mcp-install.lock";

/// Create `home` if needed and hold its [`INSTALL_LOCK`] exclusively (waiting for another
/// install of the same home to finish), for the whole install.
fn lock_home(home: &Path) -> Result<File, (PathBuf, io::Error)> {
    let path = home.join(INSTALL_LOCK);
    fs::create_dir_all(home).map_err(|e| (home.to_path_buf(), e))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| (path.clone(), e))?;
    file.lock().map_err(|e| (path.clone(), e))?;
    Ok(file)
}

/// The report when the home could not be locked: the report carries the cause once
/// ([`SdkError::HomeLock`]); every source fails with [`SdkError::HomeUnavailable`].
fn locked_out(
    sources: &[PathBuf],
    classified: Vec<Result<(SourceKind, Option<PathBuf>), SdkError>>,
    path: &Path,
    err: io::Error,
) -> InstallReport {
    let sources = sources
        .iter()
        .zip(classified)
        .map(|(source, classified)| SourceReport {
            source: source.clone(),
            kind: match classified {
                Ok((kind, _)) => kind,
                Err(e) => SourceKind::Unknown { reason: e.to_string() },
            },
            placed: Vec::new(),
            skipped: Vec::new(),
            ignored: Vec::new(),
            error: Some(SdkError::HomeUnavailable { path: path.to_path_buf() }),
        })
        .collect();
    let home_error = Some(SdkError::HomeLock { path: path.to_path_buf(), source: err });
    InstallReport { sources, home_error }
}

fn install_one(
    source: &Path,
    kind: &SourceKind,
    folder: Option<&Path>,
    home: &Path,
    options: InstallOptions,
    report: &mut SourceReport,
) -> Result<(), SdkError> {
    if let SourceKind::Unknown { reason } = kind {
        return Err(SdkError::NotRecognised { path: source.to_path_buf(), reason: reason.clone() });
    }
    if let Some(folder) = folder {
        refuse_overlap(folder, home)?;
    }
    let staging = Staging::create(home)?;
    let dir = staging.dir.clone();
    let mut parts = PartsFilter::default();
    let filled = match kind {
        SourceKind::SdkArchive => unpack(source, Some(SDK_DIR), &dir, Some(&mut parts)),
        SourceKind::SampleProgramsArchive => unpack(source, None, &dir.join(SAMPLE_PROGRAMS), None),
        SourceKind::SdkFolder | SourceKind::SampleProgramsFolder => {
            let from = folder.unwrap_or(source);
            let is_sdk = *kind == SourceKind::SdkFolder;
            let to = if is_sdk { dir.clone() } else { dir.join(SAMPLE_PROGRAMS) };
            copy_folder(from, &to, is_sdk, is_sdk.then_some(&mut parts))
        }
        SourceKind::HelpFile => copy_help_file(source, &dir.join(HELP_FILE)),
        SourceKind::Unknown { .. } => Ok(()),
    };
    let result = filled.and_then(|()| {
        report.ignored = parts.ignored.into_iter().collect();
        move_parts(&dir, home, options, report, &mut |a, b| fs::rename(a, b))
    });
    staging.finish();
    result
}

/// A staging folder inside the home, with a sibling lock file held while it is in use so that
/// [`remove_stale_staging`] never removes it from under a running install.
struct Staging {
    dir: PathBuf,
    lock_path: PathBuf,
    lock: File,
}

impl Staging {
    fn create(home: &Path) -> Result<Self, SdkError> {
        let dir = unique_path(home, STAGING_PREFIX);
        let lock_path = lock_path_for(&dir);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .map_err(|e| SdkError::io(&lock_path, e))?;
        let made = lock
            .lock()
            .and_then(|()| (&lock).write_all(LOCK_TEXT))
            .and_then(|()| fs::create_dir(&dir))
            .and_then(|()| {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(dir.join(OWNER_MARKER))?
                    .write_all(OWNER_TEXT)
            });
        if let Err(e) = made {
            let _ = fs::remove_dir_all(&dir);
            drop(lock);
            let _ = fs::remove_file(&lock_path);
            return Err(SdkError::io(&dir, e));
        }
        Ok(Self { dir, lock_path, lock })
    }

    /// Remove the folder, then release and remove the lock.
    fn finish(self) {
        let _ = fs::remove_dir_all(&self.dir);
        drop(self.lock);
        let _ = fs::remove_file(&self.lock_path);
    }
}

/// The lock file of a staging folder: the folder's name plus `.lock`, next to it.
fn lock_path_for(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().map(std::ffi::OsStr::to_os_string).unwrap_or_default();
    name.push(".lock");
    dir.with_file_name(name)
}

/// Remove staging folders a crashed install left directly in `home`: only folders named with
/// [`STAGING_PREFIX`] (never links) that hold this module's ownership marker ([`OWNER_MARKER`]),
/// last modified at least `max_age` ago (the lock file's time when there is one, else the
/// folder's), and whose lock can be taken right away. Orphaned lock files of the same age go too,
/// only when they hold this module's lock text. A folder named like a staging folder without the
/// marker is never touched. Best effort: anything that cannot be listed, read, locked or removed
/// is left alone.
pub(crate) fn remove_stale_staging(home: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(home) else {
        return;
    };
    let old_enough = |path: &Path| {
        fs::symlink_metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|time| SystemTime::now().duration_since(time).ok())
            .is_some_and(|age| age >= max_age)
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(STAGING_PREFIX) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && !kind.is_symlink() {
            // Only folders this module made: they carry the ownership marker.
            let owned = fs::symlink_metadata(path.join(OWNER_MARKER))
                .is_ok_and(|m| m.file_type().is_file());
            if !owned {
                continue;
            }
            let lock_path = lock_path_for(&path);
            let has_lock = fs::symlink_metadata(&lock_path).is_ok_and(|m| m.is_file());
            if !old_enough(if has_lock { &lock_path } else { &path }) {
                continue;
            }
            if !has_lock {
                let _ = fs::remove_dir_all(&path);
                continue;
            }
            let Ok(lock) = OpenOptions::new().read(true).write(true).open(&lock_path) else {
                continue;
            };
            if lock.try_lock().is_err() {
                continue;
            }
            let _ = fs::remove_dir_all(&path);
            drop(lock);
            let _ = fs::remove_file(&lock_path);
        } else if kind.is_file() && name.ends_with(".lock") {
            let dir = path.with_file_name(name.trim_end_matches(".lock"));
            if fs::symlink_metadata(&dir).is_ok() || !old_enough(&path) || !is_our_lock(&path) {
                continue;
            }
            let Ok(lock) = OpenOptions::new().read(true).write(true).open(&path) else {
                continue;
            };
            if lock.try_lock().is_ok() {
                drop(lock);
                let _ = fs::remove_file(&path);
            }
        }
    }
}

/// Refuse a source folder that contains the home or lies inside it. The home may not exist yet:
/// it is resolved through its nearest existing ancestor, so nothing is created before the check.
fn refuse_overlap(folder: &Path, home: &Path) -> Result<(), SdkError> {
    let a = fs::canonicalize(folder).map_err(|e| SdkError::io(folder, e))?;
    let b = resolve(home)?;
    if a.starts_with(&b) || b.starts_with(&a) {
        return Err(SdkError::Overlap {
            source_path: folder.to_path_buf(),
            home: home.to_path_buf(),
        });
    }
    Ok(())
}

/// `path` resolved for the overlap check without creating anything: walked one component at a
/// time, every component that exists is canonicalised (links resolved) before the next one is
/// applied, so `..` after an existing component goes up from where that component really is.
/// Once a component is missing, the rest is appended as written; a `..` after a missing component
/// is refused with [`SdkError::UnsafeDestination`], because it can only be resolved by creating
/// the missing folder (which `create_dir_all` would then leave behind) and its meaning would
/// depend on the platform (Windows drops `missing\..` by text, Linux needs the folder to exist).
fn resolve(path: &Path) -> Result<PathBuf, SdkError> {
    let mut parts = path.components().peekable();
    let mut start = PathBuf::new();
    while let Some(part @ (Component::Prefix(_) | Component::RootDir)) = parts.peek().copied() {
        start.push(part.as_os_str());
        parts.next();
    }
    if start.as_os_str().is_empty() {
        start.push(".");
    }
    let mut real = fs::canonicalize(&start).map_err(|e| SdkError::io(&start, e))?;
    let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
    for part in parts {
        match part {
            Component::CurDir | Component::Prefix(_) | Component::RootDir => {}
            Component::ParentDir if missing.is_empty() => {
                real.pop();
            }
            Component::ParentDir => {
                return Err(SdkError::UnsafeDestination { path: path.to_path_buf() });
            }
            Component::Normal(name) if missing.is_empty() => {
                let next = real.join(name);
                match fs::symlink_metadata(&next) {
                    Ok(_) => real = fs::canonicalize(&next).map_err(|e| SdkError::io(&next, e))?,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => missing.push(name),
                    Err(e) => return Err(SdkError::io(&next, e)),
                }
            }
            Component::Normal(name) => missing.push(name),
        }
    }
    real.extend(missing);
    Ok(real)
}

/// The top-level entries of an SDK source that are SDK parts ([`is_placeable_part`]); the names
/// of the others are collected for [`SourceReport::ignored`].
#[derive(Debug, Default)]
struct PartsFilter {
    ignored: BTreeSet<String>,
}

impl PartsFilter {
    /// Whether the entry at `parts` (below the source's `SDK` folder) belongs to an SDK part and
    /// is written; when not, its top-level name is recorded. The stripped top folder itself
    /// (no parts) is kept.
    fn keep(&mut self, parts: &[String], is_dir: bool) -> bool {
        let Some(top) = parts.first() else {
            return true;
        };
        let kind = if parts.len() == 1 && !is_dir { Kind::File } else { Kind::Dir };
        if is_placeable_part(top, kind) {
            return true;
        }
        self.ignored.insert(top.clone());
        false
    }
}

/// Move each SDK part at the top level of `staging` into `home` with `mover` (a rename;
/// injected so tests can make it fail). Anything else there is never moved: it is added to
/// [`SourceReport::ignored`] (the unpack and copy steps already leave such entries out; a
/// `chm_extract` folder is unpacked first and left out here when it holds no help page).
fn move_parts(
    staging: &Path,
    home: &Path,
    options: InstallOptions,
    report: &mut SourceReport,
    mover: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), SdkError> {
    let mut names: Vec<String> = fs::read_dir(staging)
        .map_err(|e| SdkError::io(staging, e))?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()
        .map_err(|e| SdkError::io(staging, e))?;
    names.sort();
    for name in names {
        if name == OWNER_MARKER {
            continue;
        }
        let new = staging.join(&name);
        let is_dir = fs::symlink_metadata(&new).map_err(|e| SdkError::io(&new, e))?.is_dir();
        if !qualifies_as_part(&new, &name, if is_dir { Kind::Dir } else { Kind::File }) {
            if !report.ignored.contains(&name) {
                report.ignored.push(name);
                report.ignored.sort();
            }
            continue;
        }
        let target = home.join(&name);
        match existing(home, &name)? {
            Some(old) if !options.replace => {
                report.skipped.push(SkippedPart { name, existing: old });
            }
            Some(old) => {
                let backup = unique_path(home, &format!("{BACKUP_PREFIX}-{name}"));
                mover(&old, &backup).map_err(|e| SdkError::io(&old, e))?;
                if let Err(cause) = mover(&new, &target) {
                    return match mover(&backup, &old) {
                        Ok(()) => Err(SdkError::io(&target, cause)),
                        Err(restore) => {
                            Err(SdkError::RestoreFailed { part: old, backup, cause, restore })
                        }
                    };
                }
                remove_any(&backup);
                report.placed.push(PlacedPart { name, path: target, replaced: true });
            }
            None => {
                mover(&new, &target).map_err(|e| SdkError::io(&target, e))?;
                report.placed.push(PlacedPart { name, path: target, replaced: false });
            }
        }
    }
    Ok(())
}

/// Remove a file, link or folder (links not followed); best effort.
fn remove_any(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            let _ = fs::remove_dir_all(path);
        }
        Ok(_) => {
            let _ = fs::remove_file(path).or_else(|_| fs::remove_dir(path));
        }
        Err(_) => {}
    }
}

/// The entry of `dir` called `name`, ignoring ASCII case, of any kind (links not followed), with
/// its name as it is on disk (an exact-case match first). A listing that fails is an error, never
/// "absent": only a complete listing without a match means the part is not there.
fn existing(dir: &Path, name: &str) -> Result<Option<PathBuf>, SdkError> {
    let mut found: Vec<(bool, PathBuf)> = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| SdkError::io(dir, e))? {
        let entry = entry.map_err(|e| SdkError::io(dir, e))?;
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if file_name.eq_ignore_ascii_case(name) {
            found.push((file_name != name, entry.path()));
        }
    }
    found.sort();
    Ok(found.into_iter().next().map(|(_, path)| path))
}

/// Create the folders `parts` below `root`, refusing to go through a link, junction or file.
/// `root` itself is created when missing (its parent must exist).
fn ensure_dirs(root: &Path, parts: &[String]) -> Result<PathBuf, SdkError> {
    let mut dir = root.to_path_buf();
    ensure_dir(&dir)?;
    for part in parts {
        dir.push(part);
        ensure_dir(&dir)?;
    }
    Ok(dir)
}

fn ensure_dir(dir: &Path) -> Result<(), SdkError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(SdkError::UnsafeDestination { path: dir.to_path_buf() }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(dir).map_err(|e| SdkError::io(dir, e))
        }
        Err(e) => Err(SdkError::io(dir, e)),
    }
}

/// Writes the files of one source below a target folder, enforcing the caps while streaming.
struct Sink<'a> {
    /// The archive or source folder, for errors.
    origin: &'a Path,
    /// The folder written into.
    root: &'a Path,
    /// Turns a failure reading the source into an error.
    read_error: fn(&Path, io::Error) -> SdkError,
    /// Bytes written so far.
    total: u64,
}

impl<'a> Sink<'a> {
    fn new(origin: &'a Path, root: &'a Path, read_error: fn(&Path, io::Error) -> SdkError) -> Self {
        Self { origin, root, read_error, total: 0 }
    }

    /// Write one file at `parts` from `reader`, which must yield at most `declared` bytes: the
    /// reader is cut one byte past it, so a lying header cannot write more than its own claim
    /// (already checked against the caps) plus one byte.
    fn file(
        &mut self,
        name: &str,
        parts: &[String],
        declared: u64,
        reader: impl Read,
    ) -> Result<(), SdkError> {
        let Some((file_name, dirs)) = parts.split_last() else {
            return Err(SdkError::UnsafeEntry {
                path: self.origin.to_path_buf(),
                entry: name.to_owned(),
                reason: UnsafeReason::InvalidName,
            });
        };
        let dir = ensure_dirs(self.root, dirs)?;
        let path = dir.join(file_name);
        // `create_new` fails on anything already there, a link included, so nothing is followed.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| SdkError::io(&path, e))?;
        let mut out = io::BufWriter::new(file);
        let mut limited = reader.take(declared.saturating_add(1));
        let mut buffer = vec![0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let read = match limited.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err((self.read_error)(self.origin, e)),
            };
            let chunk = buffer.get(..read).unwrap_or_default();
            out.write_all(chunk).map_err(|e| SdkError::io(&path, e))?;
            written = written.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
        }
        out.flush().map_err(|e| SdkError::io(&path, e))?;
        if written > declared {
            return Err(SdkError::SizeMismatch {
                path: self.origin.to_path_buf(),
                entry: name.to_owned(),
                declared,
            });
        }
        self.total = self.total.saturating_add(written);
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

/// A failure reading an entry's data (corrupt data, a CRC or size check of the zip reader).
fn archive_read_error(path: &Path, source: io::Error) -> SdkError {
    SdkError::Archive { path: path.to_path_buf(), source: Box::new(source) }
}

/// Unpack a checked archive into `target`, dropping the leading `strip` folder. With `parts`,
/// only the entries of SDK parts are written (every entry is still checked by [`plan`]).
fn unpack(
    path: &Path,
    strip: Option<&str>,
    target: &Path,
    mut parts: Option<&mut PartsFilter>,
) -> Result<(), SdkError> {
    let mut archive = open(path)?;
    let entries = plan(path, &archive, strip)?;
    ensure_dir(target)?;
    let mut sink = Sink::new(path, target, archive_read_error);
    for entry in entries {
        if parts.as_deref_mut().is_some_and(|p| !p.keep(&entry.parts, entry.is_dir)) {
            continue;
        }
        if entry.is_dir {
            ensure_dirs(target, &entry.parts)?;
            continue;
        }
        let file = archive
            .by_index(entry.index)
            .map_err(|e| SdkError::Archive { path: path.to_path_buf(), source: Box::new(e) })?;
        sink.file(&entry.name, &entry.parts, entry.size, file)?;
    }
    Ok(())
}

/// Copy a compiled help file to `target`.
fn copy_help_file(source: &Path, target: &Path) -> Result<(), SdkError> {
    let mut checker = Checker::new(source, false);
    let size = fs::metadata(source).map_err(|e| SdkError::io(source, e))?.len();
    let parts = vec![HELP_FILE.to_owned()];
    checker.add(HELP_FILE, &parts, false, size)?;
    let file = open_regular(source)?;
    let root = target.parent().unwrap_or(target);
    Sink::new(source, root, SdkError::io).file(HELP_FILE, &parts, size, file)
}

/// One file or folder found in a source folder.
struct FolderEntry {
    rel: String,
    parts: Vec<String>,
    path: PathBuf,
    is_dir: bool,
    size: u64,
}

/// Copy a source folder into `target` with the archive rules: links refused, names checked, the
/// count and size caps applied before copying (to the whole folder) and again while copying.
/// With `parts`, only the entries of SDK parts are copied.
fn copy_folder(
    source: &Path,
    target: &Path,
    top_level: bool,
    mut parts: Option<&mut PartsFilter>,
) -> Result<(), SdkError> {
    let entries = walk_folder(source, top_level)?;
    ensure_dir(target)?;
    let mut sink = Sink::new(source, target, SdkError::io);
    for entry in entries {
        if parts.as_deref_mut().is_some_and(|p| !p.keep(&entry.parts, entry.is_dir)) {
            continue;
        }
        if entry.is_dir {
            ensure_dirs(target, &entry.parts)?;
            continue;
        }
        // Checked again right before opening: a file swapped for a pipe since the walk would block.
        let is_file = fs::symlink_metadata(&entry.path).is_ok_and(|m| m.file_type().is_file());
        if !is_file {
            return Err(SdkError::UnsafeEntry {
                path: source.to_path_buf(),
                entry: entry.rel,
                reason: UnsafeReason::SpecialFile,
            });
        }
        let file = File::open(&entry.path).map_err(|e| SdkError::io(&entry.path, e))?;
        sink.file(&entry.rel, &entry.parts, entry.size, file)?;
    }
    Ok(())
}

/// List a source folder (breadth-first, sorted per folder) with every check applied.
fn walk_folder(source: &Path, top_level: bool) -> Result<Vec<FolderEntry>, SdkError> {
    let refuse = |rel: &str, reason| SdkError::UnsafeEntry {
        path: source.to_path_buf(),
        entry: rel.to_owned(),
        reason,
    };
    let mut checker = Checker::new(source, top_level);
    let mut out: Vec<FolderEntry> = Vec::new();
    let mut queue = std::collections::VecDeque::from([(source.to_path_buf(), String::new())]);
    while let Some((dir, prefix)) = queue.pop_front() {
        let mut items: Vec<fs::DirEntry> = fs::read_dir(&dir)
            .map_err(|e| SdkError::io(&dir, e))?
            .collect::<Result<_, _>>()
            .map_err(|e| SdkError::io(&dir, e))?;
        items.sort_by_key(fs::DirEntry::file_name);
        for item in items {
            if out.len() >= MAX_ARCHIVE_ENTRIES {
                return Err(SdkError::TooManyEntries {
                    path: source.to_path_buf(),
                    count: out.len().saturating_add(1),
                    limit: MAX_ARCHIVE_ENTRIES,
                });
            }
            let name = item.file_name();
            let lossy = name.to_string_lossy();
            let rel =
                if prefix.is_empty() { lossy.to_string() } else { format!("{prefix}/{lossy}") };
            if name.to_str().is_none() {
                return Err(refuse(&rel, UnsafeReason::InvalidName));
            }
            let kind = item.file_type().map_err(|e| SdkError::io(&item.path(), e))?;
            // A copied SDK home carries this module's install lock: machinery, not content.
            if top_level && prefix.is_empty() && kind.is_file() && lossy == INSTALL_LOCK {
                continue;
            }
            if kind.is_symlink() {
                return Err(refuse(&rel, UnsafeReason::Link));
            }
            if !kind.is_dir() && !kind.is_file() {
                return Err(refuse(&rel, UnsafeReason::SpecialFile));
            }
            let parts = safe_components(&rel).map_err(|reason| refuse(&rel, reason))?;
            let is_dir = kind.is_dir();
            let size = if is_dir {
                0
            } else {
                item.metadata().map_err(|e| SdkError::io(&item.path(), e))?.len()
            };
            checker.add(&rel, &parts, is_dir, size)?;
            if is_dir {
                queue.push_back((item.path(), rel.clone()));
            }
            out.push(FolderEntry { rel, parts, path: item.path(), is_dir, size });
        }
    }
    Ok(out)
}

/// Which SDK home [`choose_home`] picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeChoice {
    /// The SDK home to install into.
    pub path: PathBuf,
    /// Why it was picked.
    pub reason: HomeReason,
}

/// Why [`choose_home`] picked its home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeReason {
    /// `<install root>\SDK` exists and is writable.
    InstallSdkWritable,
    /// `<install root>\SDK` does not exist yet and the install root is writable, so it can be
    /// created.
    InstallRootWritable,
    /// The folder under the install root is not writable (typically Program Files without
    /// elevation), so the per-user fallback is used.
    InstallNotWritable {
        /// The folder that was tested.
        tested: PathBuf,
    },
    /// Something that is not a folder (a file, or a link to nothing) already has the name
    /// `<install root>\SDK`, so the per-user fallback is used.
    InstallSdkOccupied {
        /// What occupies the name.
        path: PathBuf,
    },
    /// No install root was given, so the per-user fallback is used.
    NoInstallRoot,
}

/// Pick where to install the SDK: `<install root>\SDK` when that folder (or the install root,
/// when the folder does not exist yet) is writable, else `user_fallback`. Writability is tested
/// by creating and removing a uniquely named empty file there.
#[must_use]
pub fn choose_home(install_root: Option<&Path>, user_fallback: &Path) -> HomeChoice {
    choose_home_with(install_root, user_fallback, probe_writable)
}

/// [`choose_home`] with the writability test injected, so the decision can be tested without a
/// read-only folder.
pub fn choose_home_with(
    install_root: Option<&Path>,
    user_fallback: &Path,
    mut writable: impl FnMut(&Path) -> bool,
) -> HomeChoice {
    let fallback = |reason| HomeChoice { path: user_fallback.to_path_buf(), reason };
    let Some(root) = install_root else {
        return fallback(HomeReason::NoInstallRoot);
    };
    match child(root, SDK_DIR, Kind::Dir) {
        Some(sdk) => {
            if writable(&sdk) {
                HomeChoice { path: sdk, reason: HomeReason::InstallSdkWritable }
            } else {
                fallback(HomeReason::InstallNotWritable { tested: sdk })
            }
        }
        None => {
            if let Some(path) = child_any(root, SDK_DIR) {
                return fallback(HomeReason::InstallSdkOccupied { path });
            }
            if root.is_dir() && writable(root) {
                HomeChoice { path: root.join(SDK_DIR), reason: HomeReason::InstallRootWritable }
            } else {
                fallback(HomeReason::InstallNotWritable { tested: root.to_path_buf() })
            }
        }
    }
}

/// Whether a new file can be created in `dir`; the probe file is removed again.
fn probe_writable(dir: &Path) -> bool {
    let probe = unique_path(dir, ".se-mcp-write-test");
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh scratch folder in the system temp folder.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("se-index-install-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn report() -> SourceReport {
        SourceReport {
            source: PathBuf::from("source"),
            kind: SourceKind::HelpFile,
            placed: Vec::new(),
            skipped: Vec::new(),
            ignored: Vec::new(),
            error: None,
        }
    }

    /// A home with an original help file and a staging folder holding its replacement.
    fn setup(name: &str) -> (PathBuf, PathBuf) {
        let home = scratch(name);
        fs::write(home.join("sesdk.chm"), "original").unwrap();
        let staging = home.join(".se-mcp-staging-test");
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("sesdk.chm"), "replacement").unwrap();
        (home, staging)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_failed_restore_keeps_the_backup_and_says_where() {
        let (home, staging) = setup("restore-fails");
        let mut calls = 0u32;
        // The first move (original to backup) works; moving the replacement in and moving the
        // backup back both fail.
        let mut mover = |from: &Path, to: &Path| {
            calls = calls.saturating_add(1);
            if calls == 1 { fs::rename(from, to) } else { Err(io::Error::other("injected")) }
        };
        let options = InstallOptions { replace: true };
        let err = move_parts(&staging, &home, options, &mut report(), &mut mover).unwrap_err();
        let SdkError::RestoreFailed { part, backup, cause, restore } = err else {
            panic!("expected RestoreFailed, got {err:?}");
        };
        assert_eq!(part, home.join("sesdk.chm"));
        assert_eq!(backup.parent(), Some(home.as_path()));
        let backup_name = backup.file_name().unwrap().to_string_lossy().into_owned();
        assert!(backup_name.starts_with(".se-mcp-backup-sesdk.chm-"), "{backup_name}");
        assert_eq!(cause.to_string(), "injected");
        assert_eq!(restore.to_string(), "injected");
        // The caller then removes its staging folder; the backup is outside it and survives.
        fs::remove_dir_all(&staging).unwrap();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "original");
        assert_eq!(names(&home), vec![backup_name]);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_failed_move_puts_the_original_back() {
        let (home, staging) = setup("move-fails");
        let mut calls = 0u32;
        // Only moving the replacement in fails.
        let mut mover = |from: &Path, to: &Path| {
            calls = calls.saturating_add(1);
            if calls == 2 { Err(io::Error::other("injected")) } else { fs::rename(from, to) }
        };
        let options = InstallOptions { replace: true };
        let err = move_parts(&staging, &home, options, &mut report(), &mut mover).unwrap_err();
        assert!(matches!(&err, SdkError::Io { path, .. } if *path == home.join("sesdk.chm")));
        assert_eq!(fs::read_to_string(home.join("sesdk.chm")).unwrap(), "original");
        assert_eq!(names(&home), vec![".se-mcp-staging-test", "sesdk.chm"]);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_successful_replace_leaves_no_backup() {
        let (home, staging) = setup("replace-works");
        let mut report = report();
        let options = InstallOptions { replace: true };
        move_parts(&staging, &home, options, &mut report, &mut |a, b| fs::rename(a, b)).unwrap();
        assert_eq!(fs::read_to_string(home.join("sesdk.chm")).unwrap(), "replacement");
        assert_eq!(names(&home), vec![".se-mcp-staging-test", "sesdk.chm"]);
        assert_eq!(
            report.placed,
            vec![PlacedPart {
                name: "sesdk.chm".into(),
                path: home.join("sesdk.chm"),
                replaced: true
            }]
        );
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn only_sdk_parts_are_moved_out_of_staging() {
        let (home, staging) = setup("parts-only");
        fs::write(home.join("Readme.txt"), "the home's readme").unwrap();
        fs::write(staging.join("Readme.txt"), "the source's readme").unwrap();
        fs::create_dir(staging.join("sesdk.chm.d")).unwrap();
        let mut report = report();
        let options = InstallOptions { replace: true };
        move_parts(&staging, &home, options, &mut report, &mut |a, b| fs::rename(a, b)).unwrap();
        assert_eq!(fs::read_to_string(home.join("Readme.txt")).unwrap(), "the home's readme");
        assert_eq!(fs::read_to_string(home.join("sesdk.chm")).unwrap(), "replacement");
        assert_eq!(report.ignored, vec!["Readme.txt", "sesdk.chm.d"]);
        assert_eq!(report.placed.len(), 1);
        assert_eq!(names(&home), vec![".se-mcp-staging-test", "Readme.txt", "sesdk.chm"]);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_part_name_of_the_wrong_kind_is_left_out() {
        let mut filter = PartsFilter::default();
        let parts = |s: &str| s.split('/').map(str::to_owned).collect::<Vec<_>>();
        assert!(filter.keep(&[], true));
        assert!(filter.keep(&parts("sesdk.chm"), false));
        assert!(filter.keep(&parts("api_samples"), true));
        assert!(filter.keep(&parts("API_Samples/Samples/cs/a.cs"), false));
        assert!(filter.keep(&parts("Sample_Programs/A/A.sln"), false));
        // A folder called like the help file, a file called like a part folder: not parts.
        assert!(!filter.keep(&parts("sesdk.chm/x.txt"), false));
        assert!(!filter.keep(&parts("Advanced"), false));
        assert!(!filter.keep(&parts("chm_extract"), false));
        // A chm_extract folder is unpacked; whether it holds help pages is checked when moving.
        assert!(filter.keep(&parts("chm_extract/page.html"), false));
        assert_eq!(
            filter.ignored.into_iter().collect::<Vec<_>>(),
            vec!["Advanced", "chm_extract", "sesdk.chm"]
        );
    }

    #[test]
    fn an_old_owned_staging_folder_without_a_lock_is_removed() {
        let home = scratch("stale-no-lock");
        // Ours: the ownership marker is inside.
        fs::create_dir(home.join(".se-mcp-staging-9-9-9")).unwrap();
        fs::write(home.join(".se-mcp-staging-9-9-9").join(OWNER_MARKER), OWNER_TEXT).unwrap();
        // Named like ours but without the marker: never ours, never removed.
        fs::create_dir(home.join(".se-mcp-staging-not-ours")).unwrap();
        fs::create_dir(home.join("Advanced")).unwrap();
        // Too young for the real age: kept.
        remove_stale_staging(&home, STALE_STAGING_AGE);
        assert_eq!(
            names(&home),
            vec![".se-mcp-staging-9-9-9", ".se-mcp-staging-not-ours", "Advanced"]
        );
        // Any age counts as old with a zero limit: ours is removed, and nothing else.
        remove_stale_staging(&home, Duration::ZERO);
        assert_eq!(names(&home), vec![".se-mcp-staging-not-ours", "Advanced"]);
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_staging_folder_this_module_made_carries_the_marker_and_lock_text() {
        let home = scratch("staging-made");
        let staging = Staging::create(&home).unwrap();
        assert_eq!(fs::read(staging.dir.join(OWNER_MARKER)).unwrap(), OWNER_TEXT);
        let lock_path = staging.lock_path.clone();
        staging.finish();
        assert_eq!(names(&home), Vec::<String>::new());
        // A leftover lock file with our text is ours; with other text it is not.
        fs::write(&lock_path, LOCK_TEXT).unwrap();
        assert!(is_our_lock(&lock_path));
        fs::write(&lock_path, "something else").unwrap();
        assert!(!is_our_lock(&lock_path));
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn resolve_walks_existing_folders_and_refuses_dotdot_after_a_missing_one() {
        let base = scratch("resolve");
        fs::create_dir(base.join("existing")).unwrap();
        let real = fs::canonicalize(&base).unwrap();
        // Missing folders are appended as written.
        assert_eq!(resolve(&base.join("a").join("b")).unwrap(), real.join("a").join("b"));
        // `..` after an existing folder goes up from where it really is.
        assert_eq!(resolve(&base.join("existing").join("..").join("c")).unwrap(), real.join("c"));
        // `..` after a missing folder is refused, whatever follows.
        let climbing = base.join("missing").join("..").join("existing");
        assert!(matches!(
            resolve(&climbing),
            Err(SdkError::UnsafeDestination { path }) if path == climbing
        ));
        // The same, relative to the current folder.
        assert!(matches!(
            resolve(Path::new("se-index-missing-folder/../x")),
            Err(SdkError::UnsafeDestination { .. })
        ));
        fs::remove_dir_all(&base).unwrap();
    }
}
