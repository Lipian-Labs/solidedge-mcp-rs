// SPDX-License-Identifier: MIT OR Apache-2.0
//! Setting up the SDK home from archives, folders or the help file, and choosing a writable home.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::archive::{Checker, classify, open, plan, safe_components};
use super::layout::{HELP_FILE, Kind, SAMPLE_PROGRAMS, SDK_DIR, child};
use super::{MAX_ARCHIVE_ENTRIES, MAX_TOTAL_BYTES, SdkError, SourceKind, UnsafeReason};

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
    /// Why the source was refused or failed; the home is then as it was before this source
    /// (unless moving a later part failed after earlier parts were placed, which `placed` lists).
    pub error: Option<SdkError>,
}

/// What [`install_sources`] did, one report per source in the order given.
#[derive(Debug, Default)]
pub struct InstallReport {
    /// One report per source.
    pub sources: Vec<SourceReport>,
}

impl InstallReport {
    /// Whether every source was set up without an error (parts skipped as present are fine).
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.sources.iter().all(|s| s.error.is_none())
    }
}

/// Unpack or copy each source into the SDK home `home`, which is created when missing.
///
/// - The SDK archive or an SDK folder: the contents of its `SDK` folder go into `home`
///   (`sesdk.chm`, `API_Samples`, `Advanced`, the readme).
/// - The sample-programs archive or folder: into `home\Sample_Programs`.
/// - A compiled help file: to `home\sesdk.chm`.
///
/// Each source is first unpacked into a staging folder inside `home` with every entry checked
/// (no absolute paths, drive prefixes, `..`, links, duplicate or case-colliding names, nothing
/// over the caps, sizes enforced while streaming) and only then moved into place part by part,
/// so a refused or failed source leaves the home as it was. A part already in the home is
/// skipped unless `options.replace` is set; then the old part is moved aside, the new one moved
/// in, and the old one deleted (put back if the move fails). Nothing is written outside `home`.
#[must_use]
pub fn install_sources(sources: &[PathBuf], home: &Path, options: InstallOptions) -> InstallReport {
    let mut report = InstallReport::default();
    for source in sources {
        let (kind, folder) = classify(source);
        let mut entry = SourceReport {
            source: source.clone(),
            kind: kind.clone(),
            placed: Vec::new(),
            skipped: Vec::new(),
            error: None,
        };
        if let Err(err) = install_one(source, &kind, folder.as_deref(), home, options, &mut entry) {
            entry.error = Some(err);
        }
        report.sources.push(entry);
    }
    report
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
    let created_home = !home.exists();
    fs::create_dir_all(home).map_err(|e| SdkError::io(home, e))?;
    if let Some(folder) = folder {
        refuse_overlap(folder, home)?;
    }
    let staging = unique_path(home, ".se-mcp-staging");
    fs::create_dir(&staging).map_err(|e| SdkError::io(&staging, e))?;
    let filled = match kind {
        SourceKind::SdkArchive => unpack(source, Some(SDK_DIR), &staging),
        SourceKind::SampleProgramsArchive => unpack(source, None, &staging.join(SAMPLE_PROGRAMS)),
        SourceKind::SdkFolder | SourceKind::SampleProgramsFolder => {
            let from = folder.unwrap_or(source);
            let to = if *kind == SourceKind::SdkFolder {
                staging.clone()
            } else {
                staging.join(SAMPLE_PROGRAMS)
            };
            copy_folder(from, &to)
        }
        SourceKind::HelpFile => copy_help_file(source, &staging.join(HELP_FILE)),
        SourceKind::Unknown { .. } => Ok(()),
    };
    let result = filled.and_then(|()| move_parts(&staging, home, options, report));
    let _ = fs::remove_dir_all(&staging);
    if result.is_err() && created_home && report.placed.is_empty() {
        let _ = fs::remove_dir(home);
    }
    result
}

/// Refuse a source folder that contains the home or lies inside it.
fn refuse_overlap(folder: &Path, home: &Path) -> Result<(), SdkError> {
    let a = fs::canonicalize(folder).map_err(|e| SdkError::io(folder, e))?;
    let b = fs::canonicalize(home).map_err(|e| SdkError::io(home, e))?;
    if a.starts_with(&b) || b.starts_with(&a) {
        return Err(SdkError::Overlap {
            source_path: folder.to_path_buf(),
            home: home.to_path_buf(),
        });
    }
    Ok(())
}

/// Move each top-level item of `staging` into `home`.
fn move_parts(
    staging: &Path,
    home: &Path,
    options: InstallOptions,
    report: &mut SourceReport,
) -> Result<(), SdkError> {
    let mut names: Vec<String> = fs::read_dir(staging)
        .map_err(|e| SdkError::io(staging, e))?
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()
        .map_err(|e| SdkError::io(staging, e))?;
    names.sort();
    for name in names {
        let new = staging.join(&name);
        let target = home.join(&name);
        match existing(home, &name) {
            Some(old) if !options.replace => {
                report.skipped.push(SkippedPart { name, existing: old });
            }
            Some(old) => {
                let aside = unique_path(staging, ".old");
                fs::rename(&old, &aside).map_err(|e| SdkError::io(&old, e))?;
                if let Err(e) = fs::rename(&new, &target) {
                    let _ = fs::rename(&aside, &old);
                    return Err(SdkError::io(&target, e));
                }
                report.placed.push(PlacedPart { name, path: target, replaced: true });
            }
            None => {
                fs::rename(&new, &target).map_err(|e| SdkError::io(&target, e))?;
                report.placed.push(PlacedPart { name, path: target, replaced: false });
            }
        }
    }
    Ok(())
}

/// The entry of `dir` called `name`, ignoring ASCII case, of any kind (links not followed).
fn existing(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if fs::symlink_metadata(&exact).is_ok() {
        return Some(exact);
    }
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// A path below `dir` that does not exist yet: `prefix-<pid>-<time>-<counter>`.
fn unique_path(dir: &Path, prefix: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{prefix}-{}-{nanos}-{n}", std::process::id()))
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

/// Unpack a checked archive into `target`, dropping the leading `strip` folder.
fn unpack(path: &Path, strip: Option<&str>, target: &Path) -> Result<(), SdkError> {
    let mut archive = open(path)?;
    let entries = plan(path, &archive, strip)?;
    ensure_dir(target)?;
    let mut sink = Sink::new(path, target, archive_read_error);
    for entry in entries {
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
    let mut checker = Checker::new(source);
    let size = fs::metadata(source).map_err(|e| SdkError::io(source, e))?.len();
    let parts = vec![HELP_FILE.to_owned()];
    checker.add(HELP_FILE, &parts, false, size)?;
    let file = File::open(source).map_err(|e| SdkError::io(source, e))?;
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
/// count and size caps applied before copying and again while copying.
fn copy_folder(source: &Path, target: &Path) -> Result<(), SdkError> {
    let entries = walk_folder(source)?;
    ensure_dir(target)?;
    let mut sink = Sink::new(source, target, SdkError::io);
    for entry in entries {
        if entry.is_dir {
            ensure_dirs(target, &entry.parts)?;
            continue;
        }
        let file = File::open(&entry.path).map_err(|e| SdkError::io(&entry.path, e))?;
        sink.file(&entry.rel, &entry.parts, entry.size, file)?;
    }
    Ok(())
}

/// List a source folder (breadth-first, sorted per folder) with every check applied.
fn walk_folder(source: &Path) -> Result<Vec<FolderEntry>, SdkError> {
    let refuse = |rel: &str, reason| SdkError::UnsafeEntry {
        path: source.to_path_buf(),
        entry: rel.to_owned(),
        reason,
    };
    let mut checker = Checker::new(source);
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
            if kind.is_symlink() {
                return Err(refuse(&rel, UnsafeReason::Link));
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
