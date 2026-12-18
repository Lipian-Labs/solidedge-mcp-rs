// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether a configured path is on the local disk or on another computer. A network location is
//! a finding: when the share cannot be reached, Solid Edge may not start.
//!
//! Network means a UNC path (`\\server\share` or `//server/share`) or a path on a drive letter
//! Windows reports as remote (`GetDriveTypeW`, through `se_com::volume`). Everything else counts
//! as local. The drive type is asked through [`DriveTypes`], so tests choose it.

use se_com::volume::{DriveKind, drive_kind};

/// Where a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// On this computer.
    Local,
    /// On another computer: a UNC path or a network drive.
    Network,
}

impl Place {
    /// `local` or `network`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Network => "network",
        }
    }
}

/// What the classification asks of Windows.
pub trait DriveTypes: Send + Sync {
    /// Whether the drive with this letter is a network drive.
    fn is_remote(&self, letter: char) -> bool;
}

/// The drive types Windows reports.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemDrives;

impl DriveTypes for SystemDrives {
    fn is_remote(&self, letter: char) -> bool {
        drive_kind(letter) == DriveKind::Remote
    }
}

/// Whether `path` starts with two slashes of either kind (`\\server\share`, `//server/share`).
#[must_use]
pub fn is_unc(path: &str) -> bool {
    let mut chars = path.trim_start().chars();
    matches!((chars.next(), chars.next()), (Some('\\' | '/'), Some('\\' | '/')))
}

/// The drive letter `path` starts with (`C:`), if any.
#[must_use]
pub fn drive_letter(path: &str) -> Option<char> {
    let mut chars = path.trim_start().chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => Some(letter),
        _ => None,
    }
}

/// Where `path` is.
#[must_use]
pub fn place_of(path: &str, drives: &dyn DriveTypes) -> Place {
    if is_unc(path) {
        return Place::Network;
    }
    match drive_letter(path) {
        Some(letter) if drives.is_remote(letter) => Place::Network,
        _ => Place::Local,
    }
}
