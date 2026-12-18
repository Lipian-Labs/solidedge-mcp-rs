// SPDX-License-Identifier: MIT OR Apache-2.0
//! The path rules against a scripted file system ([`FakeFiles`]): canonical forms, the folder
//! rule, network drives, read-only and locked files. No real file is touched, except in the
//! last test, which works on a file it makes in a fresh temporary folder.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use super::*;

/// A scripted file system: canonical forms by path (case-insensitive), files, folders, remote
/// drive letters, read-only and locked files.
#[derive(Default)]
pub(crate) struct FakeFiles {
    pub(crate) canonical: HashMap<String, String>,
    pub(crate) files: HashSet<String>,
    pub(crate) dirs: HashSet<String>,
    pub(crate) remote: Vec<char>,
    pub(crate) read_only: HashSet<String>,
    pub(crate) locked: HashSet<String>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_uppercase()
}

impl FakeFiles {
    /// A file at `path` whose canonical form is `\\?\` + `path`.
    pub(crate) fn file(mut self, path: &str) -> Self {
        self.canonical.insert(path.to_uppercase(), format!(r"\\?\{path}"));
        self.files.insert(path.to_uppercase());
        self
    }

    /// A folder at `path`, canonical as a file is.
    pub(crate) fn dir(mut self, path: &str) -> Self {
        self.canonical.insert(path.to_uppercase(), format!(r"\\?\{path}"));
        self.dirs.insert(path.to_uppercase());
        self
    }

    /// `path` resolves to `real` (a link or a junction).
    pub(crate) fn alias(mut self, path: &str, real: &str) -> Self {
        self.canonical.insert(path.to_uppercase(), real.to_owned());
        self
    }
}

impl Files for FakeFiles {
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        self.canonical
            .get(&key(path))
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "not found"))
    }

    fn is_file(&self, path: &Path) -> bool {
        self.files.contains(&key(path))
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.contains(&key(path))
    }

    fn is_remote_drive(&self, letter: char) -> bool {
        self.remote.contains(&letter.to_ascii_uppercase())
    }

    fn is_read_only(&self, path: &Path) -> io::Result<bool> {
        Ok(self.read_only.contains(&key(path)))
    }

    fn open_exclusive(&self, path: &Path) -> io::Result<()> {
        if self.locked.contains(&key(path)) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "in use"));
        }
        Ok(())
    }
}

fn copy_folder() -> FakeFiles {
    FakeFiles::default()
        .dir(r"C:\Copy")
        .file(r"C:\Copy\Top.asm")
        .file(r"C:\Copy\Bracket.par")
        .file(r"C:\Copy\Plate.psm")
        .file(r"C:\Orig\Bracket.par")
        .dir(r"C:\")
}

fn input<'a>(file: &'a str, folder: &'a str, targets: &'a [String]) -> RepointInput<'a> {
    RepointInput { file, folder, targets }
}

#[test]
fn the_verbatim_prefix_is_taken_off() {
    assert_eq!(plain(Path::new(r"\\?\C:\x\a.par")).as_deref(), Some(r"C:\x\a.par"));
    let unc = plain(Path::new(r"\\?\UNC\srv\share\a.par"));
    assert_eq!(unc.as_deref(), Some(r"\\srv\share\a.par"));
    assert_eq!(plain(Path::new(r"C:\x")).as_deref(), Some(r"C:\x"));
}

#[test]
fn paths_must_be_absolute_and_plain() {
    assert!(absolute("file", r"C:\x\a.asm").is_ok());
    for bad in ["", "  ", r"x\a.asm", r"\x\a.asm", r"C:a.asm", r"\\.\C:\a.asm", r"\\?\C:\a.asm"] {
        assert!(absolute("file", bad).is_err(), "{bad:?}");
    }
    for network in [r"\\srv\share\a.asm", "//srv/share/a.asm", r"\/srv\share\a.asm"] {
        let refused = absolute("file", network).unwrap_err();
        assert!(refused.contains("drive letter"), "{refused}");
    }
    let long = format!(r"C:\{}", "a".repeat(MAX_PATH_BYTES));
    assert!(absolute("file", &long).unwrap_err().contains("byte limit"));
}

#[test]
fn relative_paths_and_folders_follow_windows_rules() {
    assert_eq!(relative(r"C:\Copy", r"c:\copy\Sub\a.par"), Some(r"Sub\a.par"));
    assert_eq!(relative(r"C:\Copy\", r"C:\Copy\a.par"), Some("a.par"));
    assert_eq!(relative(r"C:\Copy", r"C:\Copy2\a.par"), None);
    assert_eq!(relative(r"C:\Copy", r"C:\Copy"), None);
    assert_eq!(relative(r"C:\", r"C:\a.par"), Some("a.par"));
    assert!(inside(r"C:\Copy", r"C:\Copy\a.par"));
    assert!(!inside(r"C:\Copy", r"C:\Orig\a.par"));
    assert_eq!(dir_of(r"C:\Copy\a.par"), r"C:\Copy");
    assert_eq!(dir_of("a.par"), "");
    assert!(is_root(r"C:\") && is_root(r"\\srv\share\") && !is_root(r"C:\Copy"));
}

#[test]
fn network_paths_are_told_apart() {
    let files = FakeFiles { remote: vec!['N'], ..FakeFiles::default() };
    assert!(on_network(&files, r"\\srv\share\a.par"));
    assert!(on_network(&files, r"n:\a.par"));
    assert!(!on_network(&files, r"C:\a.par"));
    assert!(on_network(&files, "odd"), "an unknown form counts as network");
}

#[test]
fn only_the_root_files_own_server_is_not_another_one() {
    let local = r"C:\Copy\Top.asm";
    let shared = r"\\SRV\share\Top.asm";
    assert!(!other_server(local, r"D:\a.par"));
    assert!(other_server(local, r"\\srv\share\a.par"));
    assert!(other_server(local, "//srv/share/a.par"));
    assert!(!other_server(shared, r"\\srv\other\a.par"));
    assert!(other_server(shared, r"\\elsewhere\share\a.par"));
    for odd in [
        r"\\?\UNC\elsewhere\share\a.par",
        r"\\.\UNC\elsewhere\share\a.par",
        r"\??\UNC\elsewhere\share\a.par",
        r" \\elsewhere\share\a.par",
        r"\share\a.par",
        "C:a.par",
        "a.par",
        "",
    ] {
        assert!(other_server(local, odd) && other_server(shared, odd), "{odd:?}");
    }
}

#[test]
fn files_must_exist_and_be_solid_edge_files() {
    let files = copy_folder().file(r"C:\Copy\notes.txt");
    assert_eq!(existing_file(&files, "file", r"c:\copy\top.asm").unwrap(), r"C:\Copy\Top.asm");
    let missing = existing_file(&files, "file", r"C:\Copy\None.asm").unwrap_err();
    assert!(missing.contains("does not exist"), "{missing}");
    let text = existing_file(&files, "file", r"C:\Copy\notes.txt").unwrap_err();
    assert!(text.contains("not a Solid Edge file"), "{text}");
    let folder = existing_file(&files, "file", r"C:\Copy").unwrap_err();
    assert!(folder.contains("not a file"), "{folder}");
    assert!(existing_folder(&files, "folder", r"C:\Copy\Top.asm").is_err());
}

#[test]
fn a_good_repoint_is_made_canonical() {
    let files = copy_folder();
    let targets = vec![r"c:\copy\bracket.par".to_owned(), r"C:\Copy\Plate.psm!M1".to_owned()];
    let checked = check_repoint(&files, &input(r"C:\Copy\Top.asm", r"C:\Copy", &targets)).unwrap();
    assert_eq!(
        checked,
        RepointPaths {
            file: r"C:\Copy\Top.asm".to_owned(),
            folder: r"C:\Copy".to_owned(),
            targets: vec![r"C:\Copy\Bracket.par".to_owned(), r"C:\Copy\Plate.psm!M1".to_owned()],
        }
    );
}

#[test]
fn every_reason_is_given_at_once() {
    let files = copy_folder();
    let targets = vec![r"C:\Orig\Bracket.par".to_owned(), r"C:\Copy\Gone.par".to_owned()];
    let reasons =
        check_repoint(&files, &input(r"C:\Orig\Bracket.par", r"C:\Copy", &targets)).unwrap_err();
    assert_eq!(reasons.len(), 3, "{reasons:#?}");
    assert!(reasons[0].contains("`file`") && reasons[0].contains("not inside"));
    assert!(reasons[1].contains("`to`") && reasons[1].contains("not inside"));
    assert!(reasons[2].contains("does not exist"));
}

#[test]
fn drive_roots_and_network_folders_are_refused() {
    let files = copy_folder();
    let reasons = check_repoint(&files, &input(r"C:\Copy\Top.asm", r"C:\", &[])).unwrap_err();
    assert!(reasons[0].contains("drive root"), "{reasons:?}");
    let files = FakeFiles { remote: vec!['C'], ..copy_folder() };
    let reasons = check_repoint(&files, &input(r"C:\Copy\Top.asm", r"C:\Copy", &[])).unwrap_err();
    assert!(reasons[0].contains("network drive"), "{reasons:?}");
    // A mapped drive's canonical form is UNC.
    let files = copy_folder().alias(r"M:\Lib", r"\\?\UNC\srv\share\Lib").dir(r"\\srv\share\Lib");
    let reasons = check_repoint(&files, &input(r"M:\Lib\Top.asm", r"M:\Lib", &[])).unwrap_err();
    assert!(reasons[0].contains("network drive"), "{reasons:?}");
}

#[test]
fn a_junction_out_of_the_folder_is_refused() {
    let files = copy_folder().alias(r"C:\Copy\Out\Bracket.par", r"\\?\C:\Orig\Bracket.par");
    let targets = vec![r"C:\Copy\Out\Bracket.par".to_owned()];
    let reasons =
        check_repoint(&files, &input(r"C:\Copy\Top.asm", r"C:\Copy", &targets)).unwrap_err();
    assert!(reasons[0].contains(r"C:\\Orig\\Bracket.par") || reasons[0].contains(r"C:\Orig"));
    assert!(reasons[0].contains("not inside"), "{reasons:?}");
}

#[test]
fn read_only_and_open_files_are_refused() {
    let mut files = copy_folder();
    files.read_only.insert(r"C:\COPY\TOP.ASM".to_owned());
    let reasons = check_repoint(&files, &input(r"C:\Copy\Top.asm", r"C:\Copy", &[])).unwrap_err();
    assert!(reasons[0].contains("read-only"), "{reasons:?}");
    let mut files = copy_folder();
    files.locked.insert(r"C:\COPY\TOP.ASM".to_owned());
    let reasons = check_repoint(&files, &input(r"C:\Copy\Top.asm", r"C:\Copy", &[])).unwrap_err();
    assert!(reasons[0].contains("open in"), "{reasons:?}");
}

#[test]
fn the_disk_checks_open_a_file_alone_without_changing_it() {
    let dir = std::env::temp_dir().join(format!("se-mcp-links-paths-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Top.asm");
    std::fs::write(&file, b"not a model").unwrap();
    let before = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert!(DiskFiles.open_exclusive(&file).is_ok());
    assert!(!DiskFiles.is_read_only(&file).unwrap());
    let held = std::fs::File::open(&file).unwrap();
    assert!(DiskFiles.open_exclusive(&file).is_err(), "a file open elsewhere is refused");
    drop(held);
    assert_eq!(std::fs::read(&file).unwrap(), b"not a model");
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), before);
    let canonical = DiskFiles.canonical(&file).unwrap();
    assert!(plain(&canonical).is_some_and(|p| !p.starts_with(r"\\?\")));
    std::fs::remove_dir_all(&dir).unwrap();
}
