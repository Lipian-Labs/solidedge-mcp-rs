// SPDX-License-Identifier: MIT OR Apache-2.0
//! Runs the SDK setup over a real Solid Edge installation and the SDK downloads on this machine
//! and reports what it found. Ignored by default: the SDK is Siemens-owned and never part of the
//! repository. Nothing is ever written into the installation; archives are unpacked into a
//! scratch folder under `target/` and removed afterwards.
//!
//! ```powershell
//! $env:SE_MCP_INSTALL = "<install root>"
//! $env:SE_MCP_SDK_ARCHIVES = "<folder with the two downloads>"
//! cargo test --release -p se-index --test sdk_real -- --ignored --nocapture
//! ```
//!
//! `SE_MCP_INSTALL` is the installation root whose `SDK` folder holds the SDK and the extracted
//! sample programs; `SE_MCP_SDK_ARCHIVES` is a folder holding the two downloaded archives. Counts
//! are printed only.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Instant;

use se_index::help::{PageOutcome, list_pages, read_page, read_sample_programs, read_toc};
use se_index::sdk::{
    CACHE_MARKER, InstallOptions, SdkHome, SdkPart, SourceKind, contents_file, decompile_help,
    identify_source, install_sources, listed_pages, sample_roots,
};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod support {
    use super::*;

    pub(crate) fn env_dir(name: &str) -> PathBuf {
        let path = std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| panic!("set {name}; see the comment at the top of this file"));
        assert!(path.is_dir(), "{name} is not a folder: {}", path.display());
        // Absolute once, so a relative setting still gives absolute paths.
        std::path::absolute(&path).unwrap()
    }

    pub(crate) fn install_sdk() -> PathBuf {
        env_dir("SE_MCP_INSTALL").join("SDK")
    }

    /// A fresh scratch folder under the target directory (never inside the installation). The
    /// name has a space on purpose: the help decompiler must cope with one.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sdk real").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Print an archive's entry count, compression methods and sizes, from its central directory.
    pub(crate) fn report_archive(kind: &SourceKind, path: &Path) {
        let mut archive = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut methods = BTreeMap::new();
        let (mut total, mut largest, mut links) = (0u64, 0u64, 0usize);
        for i in 0..archive.len() {
            let entry = archive.by_index_raw(i).unwrap();
            *methods.entry(entry.compression().to_string()).or_insert(0usize) += 1;
            total += entry.size();
            largest = largest.max(entry.size());
            links += usize::from(entry.is_symlink());
        }
        println!(
            "{kind:?}: {} entries, methods {methods:?}, {:.1} MiB uncompressed (largest entry \
             {:.1} MiB), {links} links, duplicate names: {}",
            archive.len(),
            mib(total),
            mib(largest),
            archive.has_duplicate_names()
        );
    }

    pub(crate) fn mib(bytes: u64) -> f64 {
        bytes as f64 / 1024.0 / 1024.0
    }
}

use support::{env_dir, install_sdk, mib, report_archive, scratch};

#[test]
#[ignore = "needs Solid Edge with the SDK placed in its SDK folder (SE_MCP_INSTALL)"]
fn real_install_has_every_part() {
    let status = SdkHome::inspect(&install_sdk());
    for line in status.lines("<install root>") {
        println!("{line}");
    }
    for part in [SdkPart::HelpFile, SdkPart::ApiSamples, SdkPart::Advanced, SdkPart::SamplePrograms]
    {
        assert!(status.has(part), "{part:?} missing");
    }
    assert_eq!(sample_roots(&status).len(), 2);
}

#[test]
#[ignore = "needs Solid Edge with the SDK placed in its SDK folder (SE_MCP_INSTALL), on Windows"]
fn real_help_file_decompiles_and_parses() {
    let status = SdkHome::inspect(&install_sdk());
    let chm = status.path(SdkPart::HelpFile).expect("no help file").to_path_buf();
    let cache = scratch("help cache");

    let started = Instant::now();
    let out = decompile_help(&chm, &cache).unwrap();
    let first = started.elapsed();
    assert!(out.join(CACHE_MARKER).is_file());

    let started = Instant::now();
    let again = decompile_help(&chm, &cache).unwrap();
    let second = started.elapsed();
    assert_eq!(again, out);

    let pages = list_pages(&out).unwrap();
    // A second decompile into another cache root, after the first: the same pages, and every
    // page the help file's directory lists.
    let other = scratch("help cache 2");
    let started = Instant::now();
    let out2 = decompile_help(&chm, &other).unwrap();
    let third = started.elapsed();
    let pages2 = list_pages(&out2).unwrap();
    let listed = listed_pages(&chm).unwrap().len();
    println!(
        "pages listed by the help file's directory: {listed}; first decompile {}, second \
         decompile (other cache root, {third:.2?}) {}",
        pages.len(),
        pages2.len()
    );
    assert_eq!(pages.len(), pages2.len());
    let html = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name().to_string_lossy().to_lowercase();
                name.ends_with(".html") || name.ends_with(".htm")
            })
            .count()
    };
    assert_eq!(html(&out), listed);
    assert_eq!(html(&out2), listed);
    fs::remove_dir_all(&other).unwrap();
    let toc_path = contents_file(&out).expect("no contents file");
    let toc = read_toc(&toc_path).unwrap();
    let started = Instant::now();
    let (mut parsed, mut skipped, mut diagnostics) = (0usize, 0usize, 0usize);
    for page in &pages {
        match read_page(page).unwrap_or_else(|e| panic!("{}: {e}", page.display())) {
            PageOutcome::Parsed(page) => {
                parsed += 1;
                diagnostics += page.diagnostics.len();
            }
            PageOutcome::Skipped { .. } => skipped += 1,
        }
    }
    let parse_time = started.elapsed();
    println!("help file: {:.1} MiB", mib(fs::metadata(&chm).unwrap().len()));
    println!("decompile: {first:.2?} first call, {second:.2?} second call (cache hit)");
    println!(
        "pages: {} listed, {parsed} parsed, {skipped} skipped, {diagnostics} diagnostics, \
         parsed in {parse_time:.2?}",
        pages.len()
    );
    println!("contents entries: {}", toc.entries.len());
    assert!(!pages.is_empty());
    assert!(second < first);
    fs::remove_dir_all(&cache).unwrap();
}

#[test]
#[ignore = "needs the two SDK downloads in a folder (SE_MCP_SDK_ARCHIVES)"]
fn real_archives_are_recognised_and_install() {
    let folder = env_dir("SE_MCP_SDK_ARCHIVES");
    let mut zips: Vec<PathBuf> = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
        .collect();
    zips.sort();
    let mut kinds = BTreeMap::new();
    let mut sources = Vec::new();
    for zip in &zips {
        let kind = identify_source(zip);
        match kind {
            SourceKind::SdkArchive | SourceKind::SampleProgramsArchive => {
                *kinds.entry(format!("{kind:?}")).or_insert(0usize) += 1;
                sources.push(zip.clone());
                report_archive(&kind, zip);
            }
            _ => println!("other zip: {kind:?}"),
        }
    }
    assert_eq!(
        kinds,
        BTreeMap::from([("SampleProgramsArchive".to_owned(), 1), ("SdkArchive".to_owned(), 1)])
    );

    let home = scratch("home").join("SDK");
    let started = Instant::now();
    let report = install_sources(&sources, &home, InstallOptions::default());
    let elapsed = started.elapsed();
    for source in &report.sources {
        assert!(source.error.is_none(), "{:?}", source.error);
        let placed: Vec<&str> = source.placed.iter().map(|p| p.name.as_str()).collect();
        println!(
            "{:?}: {} parts placed ({}), {} skipped, left out (not SDK parts): {:?}",
            source.kind,
            placed.len(),
            placed.join(", "),
            source.skipped.len(),
            source.ignored
        );
        // Only SDK parts are ever placed.
        for name in &placed {
            assert!(
                ["sesdk.chm", "API_Samples", "Advanced", "Sample_Programs"]
                    .iter()
                    .any(|part| part.eq_ignore_ascii_case(name)),
                "{name} is not an SDK part"
            );
        }
    }
    println!("install of both archives: {elapsed:.2?}");
    let status = SdkHome::inspect(&home);
    for part in [SdkPart::HelpFile, SdkPart::ApiSamples, SdkPart::Advanced, SdkPart::SamplePrograms]
    {
        assert!(status.has(part), "{part:?} missing after install");
    }
    assert!(home.join("API_Samples").join("Samples").is_dir());
    fs::remove_dir_all(home.parent().unwrap()).unwrap();
}

#[test]
#[ignore = "needs Solid Edge with the sample programs in its SDK folder (SE_MCP_INSTALL)"]
fn real_sample_programs_walk() {
    let status = SdkHome::inspect(&install_sdk());
    let programs = status.path(SdkPart::SamplePrograms).expect("no sample programs");
    let started = Instant::now();
    let set = read_sample_programs(programs).unwrap();
    let elapsed = started.elapsed();
    let mut by_language = BTreeMap::new();
    let mut projects = BTreeMap::new();
    for file in &set.files {
        *by_language.entry(format!("{:?}", file.language)).or_insert(0usize) += 1;
        *projects.entry(file.project.as_str()).or_insert(0usize) += 1;
    }
    println!("sample programs read in {elapsed:.2?}");
    println!("files by language: {by_language:?}");
    println!("projects with sources: {}", projects.len());
    println!("skipped by reason: {:?}", set.skipped_by_reason());
    assert!(!set.files.is_empty());
}
