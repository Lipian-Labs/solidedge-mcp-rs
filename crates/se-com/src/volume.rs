// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which kind of drive a drive letter is, from `GetDriveTypeW`. The MCP tools that write files
//! use it to refuse network drives: shared libraries live there, and a mapped drive letter
//! hides that a path is on another machine. Only reads the drive's type; touches no file.

use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::core::PCWSTR;

/// `DRIVE_NO_ROOT_DIR` (`WinBase.h`): the root path is invalid, for example nothing is mounted.
const DRIVE_NO_ROOT_DIR: u32 = 1;
/// `DRIVE_REMOVABLE`.
const DRIVE_REMOVABLE: u32 = 2;
/// `DRIVE_FIXED`.
const DRIVE_FIXED: u32 = 3;
/// `DRIVE_REMOTE`: a network drive.
const DRIVE_REMOTE: u32 = 4;
/// `DRIVE_CDROM`.
const DRIVE_CDROM: u32 = 5;
/// `DRIVE_RAMDISK`.
const DRIVE_RAMDISK: u32 = 6;

/// The kind of a drive, as `GetDriveTypeW` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DriveKind {
    /// The type cannot be determined (`DRIVE_UNKNOWN`), or the letter is not a letter.
    Unknown,
    /// Nothing is mounted at that root (`DRIVE_NO_ROOT_DIR`).
    NoRoot,
    /// Removable media, such as a USB stick.
    Removable,
    /// A fixed disk.
    Fixed,
    /// A network drive.
    Remote,
    /// An optical drive.
    CdRom,
    /// A RAM disk.
    RamDisk,
}

/// The kind of the drive with letter `letter` (`'C'` or `'c'`), read with `GetDriveTypeW` on its
/// root (`C:\`). A character that is not an ASCII letter is [`DriveKind::Unknown`].
#[must_use]
pub fn drive_kind(letter: char) -> DriveKind {
    if !letter.is_ascii_alphabetic() {
        return DriveKind::Unknown;
    }
    let root: Vec<u16> = [letter, ':', '\\']
        .iter()
        .map(|c| u16::try_from(u32::from(*c)).unwrap_or(0))
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `root` is a NUL-terminated wide string that outlives the call; the function only
    // reads it and returns a number.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    match kind {
        DRIVE_NO_ROOT_DIR => DriveKind::NoRoot,
        DRIVE_REMOVABLE => DriveKind::Removable,
        DRIVE_FIXED => DriveKind::Fixed,
        DRIVE_REMOTE => DriveKind::Remote,
        DRIVE_CDROM => DriveKind::CdRom,
        DRIVE_RAMDISK => DriveKind::RamDisk,
        _ => DriveKind::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_drive_is_not_remote_and_non_letters_are_unknown() {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        let letter = system.chars().next().unwrap();
        assert_ne!(drive_kind(letter), DriveKind::Remote);
        assert_ne!(drive_kind(letter), DriveKind::NoRoot);
        assert_eq!(drive_kind('1'), DriveKind::Unknown);
        assert_eq!(drive_kind('\\'), DriveKind::Unknown);
    }
}
