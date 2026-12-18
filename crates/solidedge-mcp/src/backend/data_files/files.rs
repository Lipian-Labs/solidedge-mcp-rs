// SPDX-License-Identifier: MIT OR Apache-2.0
//! What `se_data_files` asks of the file system, behind [`DataFs`] so tests use a fake. Every
//! call only reads: a path's metadata, a file opened for reading and dropped, a folder's names,
//! a workbook read into memory. A call on a network path may hang; the caller runs each on the
//! blocking pool under a deadline (`crate::live::data_files`).

use std::fs::{self, File};
use std::io;
use std::path::Path;

use super::workbook::Workbook;
use super::xlsx::read_workbook;

/// What a look at one path found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// It is there and can be read.
    Readable,
    /// It is not there.
    Missing,
    /// It is there (or may be) but cannot be read; the reason.
    NotReadable(String),
}

/// What the tool asks of the file system.
pub trait DataFs: Send + Sync {
    /// Whether `path` (a file or a folder) is there and can be read.
    fn probe(&self, path: &Path) -> Found;

    /// The names of the files in the folder `folder` (not of its sub-folders).
    ///
    /// # Errors
    ///
    /// When the folder cannot be listed.
    fn file_names(&self, folder: &Path) -> io::Result<Vec<String>>;

    /// The workbook at `path`, every sheet read into memory.
    ///
    /// # Errors
    ///
    /// The reason, as a phrase, when it cannot be read as a workbook.
    fn workbook(&self, path: &Path) -> Result<Workbook, String>;
}

/// The real file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiskFs;

impl DataFs for DiskFs {
    fn probe(&self, path: &Path) -> Found {
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Found::Missing,
            Err(e) => return Found::NotReadable(e.to_string()),
        };
        let read = if metadata.is_dir() {
            fs::read_dir(path).map(drop)
        } else {
            File::open(path).map(drop)
        };
        match read {
            Ok(()) => Found::Readable,
            Err(e) => Found::NotReadable(e.to_string()),
        }
    }

    fn file_names(&self, folder: &Path) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        Ok(names)
    }

    fn workbook(&self, path: &Path) -> Result<Workbook, String> {
        read_workbook(path)
    }
}
