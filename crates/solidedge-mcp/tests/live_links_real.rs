// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data tests: `se_links` and `se_links_repoint`'s backend calls against the Design
//! Manager installed on this machine, on a file the tester names.
//!
//! `SE_MCP_TEST_LINKS_FILE=<absolute path of an .asm> cargo test -p solidedge-mcp --test
//! live_links_real -- --ignored --nocapture`
//!
//! Without the variable both tests say so and pass. They never touch Solid Edge.
//!
//! - The read test only reads: the file's link tree three levels deep. It checks by a hash of
//!   its bytes and by its modification time that the file is unchanged afterwards.
//! - The repoint test works solely on copies it makes in a fresh temporary folder: the file
//!   goes to `A\`, each linked file found on disk to `B\`. The copy in `A\` still links to the
//!   original files (the copy trap); the test lists the change of every link to its copy in
//!   `B\` as a dry run (nothing may change), applies it, and reads the copy again: no link may
//!   lead outside the temporary folder any more. The named file and its linked files are
//!   checked unchanged by hash, and the temporary folder is removed.
//!
//! Both print counts and timings only, never names or paths.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use solidedge_mcp::backend::links::paths::{DiskFiles, Files, plain};
use solidedge_mcp::backend::links::{LinkTree, RepointOutcome, STATUS_OK, last_part, split_member};
use solidedge_mcp::backend::{Backend, ComBackend};
use solidedge_mcp::live::links::{
    ChangeArg, LinksArgs, RepointArgs, prepare_links, prepare_repoint,
};

/// The variable that names the file to read.
const FILE_ENV: &str = "SE_MCP_TEST_LINKS_FILE";
const TIMEOUT: Duration = Duration::from_secs(20);

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;
    use super::scratch::Scratch;

    /// The named file, or `None` (said) when the variable is unset.
    pub(crate) fn named_file() -> Option<String> {
        match std::env::var(FILE_ENV) {
            Ok(path) if !path.trim().is_empty() => Some(path.trim().to_owned()),
            _ => {
                println!("{FILE_ENV} is not set; nothing to read");
                None
            }
        }
    }

    /// A hash of the file's bytes and its modification time.
    pub(crate) fn stamp(path: &Path) -> (u64, SystemTime) {
        let bytes = std::fs::read(path).unwrap();
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        (hasher.finish(), std::fs::metadata(path).unwrap().modified().unwrap())
    }

    pub(crate) fn read(file: &str, folder: Option<&str>, depth: u32) -> (LinkTree, Duration) {
        let args = LinksArgs {
            file: file.to_owned(),
            depth: Some(depth),
            folder: folder.map(str::to_owned),
            limit: Some(2000),
        };
        let request = prepare_links(&args, &DiskFiles).unwrap();
        let started = Instant::now();
        let tree = ComBackend::solid_edge(TIMEOUT).links(&request).unwrap();
        (tree, started.elapsed())
    }

    pub(crate) fn summary(label: &str, tree: &LinkTree, took: Duration) {
        let missing = tree.items.iter().filter(|i| i.status != Some(STATUS_OK)).count();
        let outside = tree.items.iter().filter(|i| i.outside).count();
        let above = tree.items.iter().filter(|i| i.shown_above).count();
        println!(
            "{label}: {} links, {} files, {missing} not ok, {outside} outside, {above} shown \
             above, {} calls, walk {:.1} ms, call {:.1} ms, stop {:?}, {} notes",
            tree.items.len(),
            tree.stats.files,
            tree.stats.calls,
            tree.stats.elapsed.as_secs_f64() * 1000.0,
            took.as_secs_f64() * 1000.0,
            tree.stop.is_some(),
            tree.notes.len()
        );
    }

    /// A fresh temporary folder with `A` and `B` in it, and its canonical path; the guard
    /// removes the folder when dropped.
    pub(crate) fn scratch() -> (Scratch, PathBuf) {
        let scratch = Scratch::new("links-real");
        let dir = scratch.path();
        std::fs::create_dir(dir.join("A")).unwrap();
        std::fs::create_dir(dir.join("B")).unwrap();
        let canonical = PathBuf::from(plain(&DiskFiles.canonical(dir).unwrap()).unwrap());
        (scratch, canonical)
    }

    /// The direct links of `tree` whose file is on disk, once each, with their file.
    pub(crate) fn linked_files(tree: &LinkTree) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for info in tree.items.iter().filter(|i| i.path.len() == 1 && i.on_disk == Some(true)) {
            let Some(full) = info.full_name.clone() else { continue };
            let file = split_member(&full).0.to_owned();
            let name = last_part(&file).to_uppercase();
            if !out.iter().any(|(_, f)| last_part(f).to_uppercase() == name) {
                out.push((full, file));
            }
        }
        out
    }

    /// The link of `tree` to a file named `name`, as Design Manager gives it.
    pub(crate) fn link_named(tree: &LinkTree, name: &str) -> Option<String> {
        let names = tree.items.iter().filter_map(|i| i.full_name.as_deref());
        let same =
            |full: &&str| last_part(split_member(full).0).to_uppercase() == name.to_uppercase();
        names.into_iter().find(same).map(str::to_owned)
    }
}

use support::*;

#[test]
#[ignore = "needs Design Manager and SE_MCP_TEST_LINKS_FILE; only reads"]
fn the_link_tree_of_a_real_file_is_read_without_changing_it() {
    let Some(file) = named_file() else { return };
    let before = stamp(Path::new(&file));
    let (tree, took) = read(&file, None, 3);
    summary("read", &tree, took);
    assert_eq!(stamp(Path::new(&file)), before, "reading must not change the file");
}

#[test]
#[ignore = "needs Design Manager and SE_MCP_TEST_LINKS_FILE; writes only copies it makes"]
fn copies_are_repointed_into_their_own_folder() {
    let Some(file) = named_file() else { return };
    let original = stamp(Path::new(&file));
    let (tree, _) = read(&file, None, 1);
    let linked = linked_files(&tree);
    let stamps: Vec<_> = linked.iter().map(|(_, f)| stamp(Path::new(f))).collect();
    let (_scratch, dir) = scratch();
    let copy = dir.join("A").join(last_part(&file));
    std::fs::copy(&file, &copy).unwrap();
    // Design Manager names a file next to the document first, else the stored path, so the
    // links are asked of the copy where it lies now.
    let (moved, _) = read(copy.to_str().unwrap(), None, 1);
    let mut changes = Vec::new();
    for (_, target) in &linked {
        let full = link_named(&moved, last_part(target)).expect("the copy keeps its links");
        let to = dir.join("B").join(last_part(target));
        std::fs::copy(target, &to).unwrap();
        let member = split_member(&full).1.map(|m| format!("!{m}")).unwrap_or_default();
        changes.push(ChangeArg { from: full, to: format!("{}{member}", to.display()) });
    }
    println!("copied 1 file and {} linked files", linked.len());
    if changes.is_empty() {
        println!("the file has no linked files on disk; nothing to repoint");
        return;
    }
    let copy_text = copy.to_str().unwrap().to_owned();
    let mut args = RepointArgs {
        file: copy_text.clone(),
        folder: dir.to_str().unwrap().to_owned(),
        changes,
        apply: Some(false),
    };
    let backend = ComBackend::solid_edge(TIMEOUT);
    let copied = stamp(&copy);
    let spec = prepare_repoint(&args, &DiskFiles).unwrap();
    let started = Instant::now();
    let dry = backend.links_repoint(&spec).unwrap();
    println!("dry run: {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    assert!(matches!(dry.outcome, RepointOutcome::DryRun { .. }), "{:?}", dry.outcome);
    assert_eq!(stamp(&copy), copied, "a dry run must not write");
    args.apply = Some(true);
    let spec = prepare_repoint(&args, &DiskFiles).unwrap();
    let started = Instant::now();
    let done = backend.links_repoint(&spec).unwrap();
    println!("apply: {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    let RepointOutcome::Applied { done: made, failed, not_sent } = &done.outcome else {
        panic!("not applied: {:?}", done.outcome)
    };
    println!("changed {}, failed {}, not sent {}", made.len(), failed.is_some(), not_sent.len());
    assert!(failed.is_none() && not_sent.is_empty());
    let (after, took) = read(&copy_text, dir.to_str(), 1);
    summary("copy after", &after, took);
    assert!(after.items.iter().all(|i| !i.outside), "every link stays in the folder");
    assert_eq!(stamp(Path::new(&file)), original, "the named file is unchanged");
    for ((_, target), before) in linked.iter().zip(&stamps) {
        assert_eq!(&stamp(Path::new(target)), before, "a linked original is unchanged");
    }
}
