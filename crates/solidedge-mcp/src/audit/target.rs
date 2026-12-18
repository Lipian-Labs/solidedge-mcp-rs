// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the audit log goes: the [`AuditSetting`] of the server options, and the folder the
//! environment gives `serve`: `SE_MCP_AUDIT` (an absolute folder on a local drive) > `audit` in
//! the per-user data folder ([`crate::paths::data_dir`]), `%LOCALAPPDATA%\solidedge-mcp-rs\audit`.
//!
//! As for every variable in [`crate::paths`], an empty value counts as unset. The log never
//! leaves the machine, so a value that is not an absolute path, is a UNC or device path, or lies
//! on a drive Windows reports as a network drive ([`crate::paths::on_network`]) is not used: the
//! default is, with a warning for stderr. The environment never turns the log off;
//! [`AuditSetting::Off`] exists for tests, which must not write to the real per-user folder.

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::paths::{self, Env};

/// Names the audit log folder, overriding the per-user default. Must be an absolute path on a
/// local drive.
pub const AUDIT_ENV: &str = "SE_MCP_AUDIT";
/// The folder under the per-user data folder that holds the audit log.
pub const AUDIT_DIR_NAME: &str = "audit";
/// The size at which a log file is full and the next one is begun: 10 MiB.
pub const MAX_FILE_BYTES: u64 = 10_485_760;
/// The most characters of a refused `SE_MCP_AUDIT` value shown in the warning.
const MAX_SHOWN_CHARS: usize = 120;

/// The audit log folder and the size cap of its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFolder {
    /// The folder, created when the first line is written.
    pub path: PathBuf,
    /// The size in bytes at which a file is full and the next one is begun (at least 1).
    pub max_file_bytes: u64,
}

impl AuditFolder {
    /// `path` with the normal size cap, [`MAX_FILE_BYTES`].
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path, max_file_bytes: MAX_FILE_BYTES }
    }
}

/// Whether and where the server records its write tool calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditSetting {
    /// Every call of a tool that is not read-only is recorded in this folder.
    Folder(AuditFolder),
    /// Nothing is recorded. For tests only: [`AuditSetting::from_env`] never gives it.
    Off,
}

impl AuditSetting {
    /// The setting for `serve`: the folder `SE_MCP_AUDIT` names when it is an absolute path on a
    /// local drive, else the per-user default; and a warning when `SE_MCP_AUDIT` was set but not
    /// used.
    ///
    /// # Errors
    ///
    /// [`NoAuditFolder`] when the default is needed and `LOCALAPPDATA` is unset.
    pub fn from_env(env: &dyn Env) -> Result<(Self, Option<String>), NoAuditFolder> {
        let (folder, warning) = audit_folder(env)?;
        Ok((Self::Folder(AuditFolder::new(folder)), warning))
    }

    /// The folder, `None` when the log is off.
    #[must_use]
    pub fn folder(&self) -> Option<&Path> {
        match self {
            Self::Folder(folder) => Some(&folder.path),
            Self::Off => None,
        }
    }
}

/// No folder for the audit log could be worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoAuditFolder;

impl fmt::Display for NoAuditFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "cannot tell where to keep the audit log: LOCALAPPDATA is not set; set {AUDIT_ENV} to \
             an absolute folder"
        )
    }
}

impl std::error::Error for NoAuditFolder {}

/// The audit folder and the warning of [`AuditSetting::from_env`].
fn audit_folder(env: &dyn Env) -> Result<(PathBuf, Option<String>), NoAuditFolder> {
    let named = env.var(AUDIT_ENV).filter(|value| !value.is_empty());
    if let Some(value) = &named
        && is_local_folder(value, env)
    {
        return Ok((PathBuf::from(value), None));
    }
    let folder = paths::data_dir(env).map_err(|_| NoAuditFolder)?.join(AUDIT_DIR_NAME);
    let warning = named.map(|value| not_local(&value, &folder));
    Ok((folder, warning))
}

/// Whether `value` is an absolute folder on a local drive: not relative, not a UNC or device
/// path, not on a network drive, and valid Unicode (so it can be checked).
fn is_local_folder(value: &OsStr, env: &dyn Env) -> bool {
    let Some(text) = value.to_str() else {
        return false;
    };
    Path::new(text).is_absolute() && !paths::on_network(text, |letter| env.is_remote_drive(letter))
}

/// The warning for an `SE_MCP_AUDIT` value that is not used.
fn not_local(value: &OsStr, folder: &Path) -> String {
    let shown: String = value.to_string_lossy().chars().take(MAX_SHOWN_CHARS).collect();
    format!(
        "{AUDIT_ENV}=\"{shown}\" is not an absolute folder on a local drive; the audit log is kept \
         in {} instead",
        folder.display()
    )
}

#[cfg(test)]
mod tests;
