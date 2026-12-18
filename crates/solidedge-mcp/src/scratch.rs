// SPDX-License-Identifier: MIT OR Apache-2.0
//! A scratch folder for one test, removed when the test ends, also when it fails.
//!
//! Test code only. The unit tests reach it as `crate::scratch` (declared under `cfg(test)` in
//! `lib.rs`); an integration test under `tests/` cannot see the library's test-only items, so it
//! includes this same file with `#[path = "../src/scratch.rs"] mod scratch;`. There is one copy
//! of the guard, and nothing is added to the library's public items.
#![cfg(test)]

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The counter that keeps the scratch folders of one process apart.
static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

/// How many names are tried before giving up (folders left by an earlier process with the same
/// process id can take some of them).
const MAX_NAME_TRIES: u32 = 1000;

/// A new folder under the system's temporary folder, removed with everything in it when dropped.
#[derive(Debug)]
pub(crate) struct Scratch {
    /// The folder this guard created.
    path: PathBuf,
}

impl Scratch {
    /// Creates `solidedge-mcp-<label>-<process id>-<counter>` under the system's temporary
    /// folder. The folder is created exclusively: a name that exists already is never reused,
    /// the next counter is tried instead, so two guards never share a folder.
    pub(crate) fn new(label: &str) -> Self {
        let base = std::env::temp_dir();
        let process = std::process::id();
        for _ in 0..MAX_NAME_TRIES {
            let number = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("solidedge-mcp-{label}-{process}-{number}"));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => panic!("the scratch folder of {label} was not created: {e}"),
            }
        }
        panic!("no free scratch folder name for {label} in {MAX_NAME_TRIES} tries");
    }

    /// The folder.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A failed removal is ignored on purpose. This runs while a failed test unwinds, and a
        // second panic during unwinding aborts the whole test process, which would hide the
        // failure that matters. A folder left behind is the lesser harm.
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_exists_while_the_guard_lives_and_is_gone_after() {
        let scratch = Scratch::new("scratch-empty");
        let path = scratch.path().to_path_buf();
        assert!(path.is_dir());
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
        drop(scratch);
        assert!(!path.exists());
    }

    #[test]
    fn a_folder_that_holds_files_and_folders_is_removed_too() {
        let scratch = Scratch::new("scratch-full");
        let path = scratch.path().to_path_buf();
        fs::write(path.join("a.txt"), b"invented").unwrap();
        fs::create_dir(path.join("inner")).unwrap();
        fs::write(path.join("inner").join("b.txt"), b"invented").unwrap();
        drop(scratch);
        assert!(!path.exists());
    }

    #[test]
    fn two_guards_with_one_label_get_different_folders() {
        let first = Scratch::new("scratch-twice");
        let second = Scratch::new("scratch-twice");
        assert_ne!(first.path(), second.path());
        assert!(first.path().is_dir() && second.path().is_dir());
    }

    #[test]
    fn the_folder_is_removed_when_the_test_panics() {
        let caught = std::panic::catch_unwind(|| {
            let scratch = Scratch::new("scratch-panic");
            let path = scratch.path().to_path_buf();
            std::panic::panic_any(path);
        });
        let path = caught.unwrap_err().downcast::<PathBuf>().unwrap();
        assert!(!path.exists());
    }
}
