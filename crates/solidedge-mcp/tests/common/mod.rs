// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared test helpers: lay the synthetic fixtures of `se-index` out the way real sources are
//! laid out (an IDL folder; an SDK folder with `chm_extract` and `API_Samples/Samples`) in a
//! scratch folder, and build an index from them through the same code path as
//! `index build --idl ... --sdk ...`.
#![cfg(test)]
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use solidedge_mcp::index_build::{self, BuildPlan, BuildSummary, SignatureSource};
use solidedge_mcp::paths;

/// The fixtures folder of `se-index`.
pub fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("se-index")
        .join("tests")
        .join("fixtures")
}

/// A fresh, empty scratch folder under the target directory.
pub fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// The source folders laid out in `dir`.
pub struct Sources {
    /// `dir/idl`: synthetic.idl, gizmo.idl, other.idl.
    pub idl: PathBuf,
    /// `dir/sdk`: `chm_extract` (the help pages and `toc.hhc`) and `API_Samples/Samples`.
    pub sdk: PathBuf,
}

/// Lay the fixtures out in `dir`.
pub fn sources(dir: &Path) -> Sources {
    let idl = dir.join("idl");
    fs::create_dir_all(&idl).unwrap();
    for (folder, file) in [("idl", "synthetic.idl"), ("db", "gizmo.idl"), ("db", "other.idl")] {
        fs::copy(fixtures().join(folder).join(file), idl.join(file)).unwrap();
    }
    let sdk = dir.join("sdk");
    let help = sdk.join("chm_extract");
    fs::create_dir_all(&help).unwrap();
    for entry in fs::read_dir(fixtures().join("help")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), help.join(entry.file_name())).unwrap();
        }
    }
    copy_tree(&fixtures().join("help").join("samples"), &sdk.join("API_Samples").join("Samples"));
    Sources { idl, sdk }
}

/// Build `dir/index.db` from the fixtures, with or without help.
pub fn build_index(dir: &Path, with_help: bool) -> (PathBuf, BuildSummary) {
    let sources = sources(dir);
    let index = dir.join("index.db");
    let help = with_help.then(|| paths::find_help(&sources.sdk).unwrap());
    let plan = BuildPlan {
        index: index.clone(),
        signatures: SignatureSource::Idl { dir: sources.idl },
        help,
    };
    let summary = index_build::build(&plan, &mut |_| {}).unwrap();
    (index, summary)
}
