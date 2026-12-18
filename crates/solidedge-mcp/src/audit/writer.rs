// SPDX-License-Identifier: MIT OR Apache-2.0
//! The log files and the call numbering.
//!
//! [`LogFiles`] appends whole lines to `audit-YYYY-MM.jsonl` in the folder, by UTC month; once a
//! file holds the size cap the month goes on in `audit-YYYY-MM-2.jsonl`, `-3`, and so on. Files
//! are only ever opened to append: nothing is rewritten or deleted. The folder is created when
//! missing. A mutex keeps lines whole when calls overlap: each line is one `write_all` of the
//! whole line with its newline, then a flush. When a write fails part-way, the next line written
//! to that file begins with a line break, so the damaged line stays on its own and the next record
//! is whole.
//!
//! [`AuditLog`] numbers the calls of one server (from 1, shared by a call's two lines) and writes
//! the start and end lines.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime};

use serde_json::{Map, Value};

use super::record::{self, Ending, Line, Phase};
use super::target::AuditFolder;
use super::time::{Month, UtcTime};
use crate::mode::Mode;
use crate::paths;

/// The most files one month may take; beyond that no line can be written.
pub(crate) const MAX_PARTS: u32 = 999;
/// The number of the first call of a server.
const FIRST_ID: u64 = 1;
/// The start of every log file name.
const FILE_PREFIX: &str = "audit-";
/// The extension of every log file: JSON Lines.
const FILE_EXTENSION: &str = "jsonl";

/// Why a line could not be written.
#[derive(Debug)]
pub(crate) enum AuditError {
    /// The folder could not be created.
    Folder(io::Error),
    /// A log file could not be looked at, opened or written.
    File {
        /// The file name (not the whole path).
        name: String,
        /// What the system said.
        cause: io::Error,
    },
    /// The line could not be encoded.
    Encode(serde_json::Error),
    /// Every file of the month holds the size cap.
    Full {
        /// The month, `2026-01`.
        month: String,
    },
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Folder(cause) => write!(f, "the folder cannot be created: {cause}"),
            Self::File { name, cause } => write!(f, "{name} cannot be written: {cause}"),
            Self::Encode(cause) => write!(f, "the line cannot be encoded: {cause}"),
            Self::Full { month } => write!(f, "all {MAX_PARTS} files of {month} are full"),
        }
    }
}

impl std::error::Error for AuditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Folder(cause) | Self::File { cause, .. } => Some(cause),
            Self::Encode(cause) => Some(cause),
            Self::Full { .. } => None,
        }
    }
}

/// The name of a month's file: `audit-2026-01.jsonl` for part 1, `audit-2026-01-2.jsonl` after.
pub(crate) fn file_name(month: Month, part: u32) -> String {
    if part <= 1 {
        format!("{FILE_PREFIX}{month}.{FILE_EXTENSION}")
    } else {
        format!("{FILE_PREFIX}{month}-{part}.{FILE_EXTENSION}")
    }
}

/// The file last written: its month and part, so a full file is passed over only once; and the
/// file whose last write failed, which may end in part of a line.
#[derive(Debug, Default)]
struct Cursor {
    month: Option<Month>,
    part: u32,
    broken: Option<PathBuf>,
}

/// Writes one buffer to an open log file: [`write_whole`], or a stand-in that fails in tests.
type WriteBytes = fn(&mut File, &[u8]) -> io::Result<()>;

/// The files of one audit folder.
#[derive(Debug)]
pub(crate) struct LogFiles {
    folder: PathBuf,
    max_file_bytes: u64,
    cursor: Mutex<Cursor>,
    write_bytes: WriteBytes,
}

impl LogFiles {
    /// The files of `folder` (nothing is created yet).
    pub(crate) fn new(folder: &AuditFolder) -> Self {
        Self {
            folder: folder.path.clone(),
            max_file_bytes: folder.max_file_bytes.max(1),
            cursor: Mutex::default(),
            write_bytes: write_whole,
        }
    }

    /// The folder.
    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// Append `line` (one whole line, newline included) to the current file of `month`.
    pub(crate) fn append(&self, line: &[u8], month: Month) -> Result<(), AuditError> {
        // A panic while the lock was held leaves nothing half done in the cursor.
        let mut cursor = self.cursor.lock().unwrap_or_else(PoisonError::into_inner);
        fs::create_dir_all(&self.folder).map_err(AuditError::Folder)?;
        let from = if cursor.month == Some(month) { cursor.part } else { 1 };
        let (path, part) = self.free_file(month, from)?;
        cursor.month = Some(month);
        cursor.part = part;
        let mut file = open_append(&path)?;
        let bytes: Cow<'_, [u8]> = if cursor.broken.as_ref() == Some(&path) {
            Cow::Owned([b"\n".as_slice(), line].concat())
        } else {
            Cow::Borrowed(line)
        };
        let written = (self.write_bytes)(&mut file, &bytes);
        cursor.broken = written.is_err().then(|| path.clone());
        written.map_err(|cause| file_error(&path, cause))
    }

    /// The first file of `month` from part `from` on that is not full, and its part.
    fn free_file(&self, month: Month, from: u32) -> Result<(PathBuf, u32), AuditError> {
        for part in from.max(1)..=MAX_PARTS {
            let path = self.folder.join(file_name(month, part));
            match fs::metadata(&path) {
                Ok(meta) if meta.len() >= self.max_file_bytes => {}
                Ok(_) => return Ok((path, part)),
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok((path, part)),
                Err(cause) => return Err(file_error(&path, cause)),
            }
        }
        Err(AuditError::Full { month: month.to_string() })
    }
}

/// Open `path` to append, created when missing.
fn open_append(path: &Path) -> Result<File, AuditError> {
    OpenOptions::new().create(true).append(true).open(path).map_err(|cause| file_error(path, cause))
}

/// Write `bytes` with one call, then flush.
fn write_whole(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.flush()
}

fn file_error(path: &Path, cause: io::Error) -> AuditError {
    AuditError::File { name: paths::last_component(path), cause }
}

/// A call whose start line was written.
#[derive(Debug)]
pub(crate) struct Started {
    id: u64,
    tool: String,
    args: Value,
    began: Instant,
}

/// The audit log of one server: its files, its mode and the call numbering.
#[derive(Debug)]
pub(crate) struct AuditLog {
    files: LogFiles,
    mode: Mode,
    pid: u32,
    next_id: AtomicU64,
}

impl AuditLog {
    /// The log of a server running in `mode`, in `folder` (created on the first line).
    pub(crate) fn new(folder: &AuditFolder, mode: Mode) -> Self {
        Self {
            files: LogFiles::new(folder),
            mode,
            pid: std::process::id(),
            next_id: AtomicU64::new(FIRST_ID),
        }
    }

    /// The folder.
    pub(crate) fn folder(&self) -> &Path {
        self.files.folder()
    }

    /// Number the call and write its start line, with the arguments in short.
    ///
    /// # Errors
    ///
    /// When the line could not be written; the call must then not run.
    pub(crate) fn start(
        &self,
        tool: &str,
        args: &Map<String, Value>,
    ) -> Result<Started, AuditError> {
        let started = Started {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            tool: tool.to_owned(),
            args: record::short_args(args),
            began: Instant::now(),
        };
        self.write(&started, None)?;
        Ok(started)
    }

    /// Write the end line of a started call.
    ///
    /// # Errors
    ///
    /// When the line could not be written.
    pub(crate) fn end(&self, started: &Started, ending: &Ending) -> Result<(), AuditError> {
        self.write(started, Some(ending))
    }

    /// Write the start line (`ending` is `None`) or the end line of a call.
    fn write(&self, started: &Started, ending: Option<&Ending>) -> Result<(), AuditError> {
        let now = UtcTime::from_system(SystemTime::now());
        let line = Line {
            ts: now.to_string(),
            phase: if ending.is_some() { Phase::End } else { Phase::Start },
            id: started.id,
            pid: self.pid,
            tool: &started.tool,
            mode: self.mode.as_str(),
            args: &started.args,
            outcome: ending.map(|e| e.outcome),
            ms: ending.map(|_| elapsed_ms(started.began)),
            text: ending.map(|e| e.text.as_str()),
        };
        let bytes = record::encode(&line).map_err(AuditError::Encode)?;
        self.files.append(&bytes, now.month())
    }
}

/// Milliseconds since `began`, saturating.
fn elapsed_ms(began: Instant) -> u64 {
    u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
