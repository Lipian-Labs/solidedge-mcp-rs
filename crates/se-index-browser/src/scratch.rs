// SPDX-License-Identifier: MIT OR Apache-2.0
//! A scratch folder for one test, removed when the guard is dropped.

use std::fs;
use std::path::{Path, PathBuf};

/// A fresh folder under the system's temporary folder.
pub struct Scratch(PathBuf);

impl Scratch {
    /// A new, empty folder for the test `name` of this process.
    pub fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("se-index-browser-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// The folder.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Left behind when a file in it is still open; the system's cleanup takes it then.
        let _ = fs::remove_dir_all(&self.0);
    }
}
