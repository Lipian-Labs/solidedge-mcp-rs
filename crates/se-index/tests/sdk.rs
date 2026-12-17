// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests for `se_index::sdk`. Every folder and archive is built at test time in a scratch folder
//! from invented content; expected values are written by hand.

use std::fs;
use std::path::{Path, PathBuf};

use se_index::sdk::{
    PartStatus, SampleRoot, SampleRootKind, SdkHome, SdkLocation, SdkPart, SdkSource, SdkStatus,
    sample_roots,
};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A fresh, empty scratch folder under the target directory.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sdk").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Write `text` to `root/rel`, creating folders.
    pub(crate) fn put(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Build an invented SDK home with the named parts in `dir`.
    pub(crate) fn home_with(dir: &Path, parts: &[SdkPart]) {
        fs::create_dir_all(dir).unwrap();
        for part in parts {
            match part {
                SdkPart::HelpFile => put(dir, "sesdk.chm", "SYNTHETIC FIXTURE help"),
                SdkPart::ApiSamples => put(dir, "API_Samples/Samples/cs/Demo/Demo.cs", "// x"),
                SdkPart::Advanced => put(dir, "Advanced/notes.txt", "x"),
                SdkPart::SamplePrograms => put(dir, "Sample_Programs/Demo/Demo.sln", "x"),
                SdkPart::ExtractedHelp => {
                    put(dir, "chm_extract/toc.hhc", "<ul></ul>");
                    put(dir, "chm_extract/FixtureLib~Widget.html", "<html></html>");
                }
            }
        }
    }

    pub(crate) fn status(home: &Path, found: &[(SdkPart, PathBuf)]) -> SdkStatus {
        SdkStatus {
            home: home.to_path_buf(),
            parts: SdkPart::ALL
                .iter()
                .map(|&part| PartStatus {
                    part,
                    path: found.iter().find(|(p, _)| *p == part).map(|(_, path)| path.clone()),
                })
                .collect(),
        }
    }

    /// Make a named pipe with `mkfifo`.
    #[cfg(unix)]
    pub(crate) fn mkfifo(path: &Path) {
        let status = std::process::Command::new("mkfifo").arg(path).status().unwrap();
        assert!(status.success(), "mkfifo {} failed: {status}", path.display());
    }

    /// Run `f` on its own thread and fail if it takes more than ten seconds, so a regression that
    /// opens a pipe (which blocks for ever with no writer) fails the test instead of hanging it.
    /// The stuck thread is left behind; the test process ends anyway.
    #[cfg(unix)]
    pub(crate) fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(f());
        });
        receive
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("blocked: something opened the pipe")
    }
}

use support::{home_with, put, scratch, status};

// ---------------------------------------------------------------------------------------------
// Layout and detection
// ---------------------------------------------------------------------------------------------

const ROOT: &str = r"C:\Example\Solid Edge";

#[test]
fn inspect_a_complete_home() {
    let home = scratch("complete");
    home_with(
        &home,
        &[SdkPart::HelpFile, SdkPart::ApiSamples, SdkPart::Advanced, SdkPart::SamplePrograms],
    );
    let got = SdkHome::inspect(&home);
    let expected = status(
        &home,
        &[
            (SdkPart::HelpFile, home.join("sesdk.chm")),
            (SdkPart::ApiSamples, home.join("API_Samples")),
            (SdkPart::Advanced, home.join("Advanced")),
            (SdkPart::SamplePrograms, home.join("Sample_Programs")),
        ],
    );
    assert_eq!(got, expected);
    assert_eq!(got.missing(), Vec::<SdkPart>::new());
    assert_eq!(
        got.lines(ROOT),
        vec![
            format!("SDK home: {}", home.display()),
            format!("Found the SDK help file: {}", home.join("sesdk.chm").display()),
            format!("Found the API samples: {}", home.join("API_Samples").display()),
            format!("Found the advanced SDK material: {}", home.join("Advanced").display()),
            format!("Found the sample programs: {}", home.join("Sample_Programs").display()),
        ]
    );
}

#[test]
fn missing_part_lines_are_one_sentence_each() {
    let home = scratch("empty-home");
    let got = SdkHome::inspect(&home);
    assert_eq!(got, status(&home, &[]));
    assert_eq!(
        got.lines("<install root>"),
        vec![
            format!("SDK home: {}", home.display()),
            "Missing the SDK help file, which adds the reference pages, programming guides and \
             table of contents; it belongs at <install root>\\SDK\\sesdk.chm."
                .to_owned(),
            "Missing the API samples, which add short C# and Visual Basic samples showing the \
             API in use; it belongs at <install root>\\SDK\\API_Samples."
                .to_owned(),
            "Missing the advanced SDK material, which completes the SDK copy with its advanced \
             material; it belongs at <install root>\\SDK\\Advanced."
                .to_owned(),
            "Missing the sample programs, which add complete C#, Visual Basic and C++ sample \
             projects from the separate sample-programs download; it belongs at \
             <install root>\\SDK\\Sample_Programs."
                .to_owned(),
        ]
    );
}

#[test]
fn every_missing_part_combination() {
    let four = [SdkPart::HelpFile, SdkPart::ApiSamples, SdkPart::Advanced, SdkPart::SamplePrograms];
    for mask in 0u8..16 {
        let present: Vec<SdkPart> = four
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, p)| *p)
            .collect();
        let home = scratch(&format!("combo-{mask}"));
        home_with(&home, &present);
        let got = SdkHome::inspect(&home);
        let absent: Vec<SdkPart> = four.iter().copied().filter(|p| !present.contains(p)).collect();
        assert_eq!(got.missing(), absent, "mask {mask}");
        for part in four {
            assert_eq!(got.has(part), present.contains(&part), "mask {mask} {part:?}");
        }
        let lines = got.lines(ROOT);
        assert_eq!(lines.len(), 5, "mask {mask}: home line plus one per part");
        let missing_lines = lines.iter().filter(|l| l.starts_with("Missing ")).count();
        assert_eq!(missing_lines, absent.len(), "mask {mask}");
        for part in &absent {
            let tail = format!("; it belongs at {ROOT}\\SDK\\{}.", part.file_name());
            assert!(lines.iter().any(|l| l.ends_with(&tail)), "mask {mask}: no line for {part:?}");
        }
    }
}

#[test]
fn explicit_path_forms() {
    let base = scratch("forms");
    let home = base.join("SDK");
    home_with(&home, &[SdkPart::HelpFile, SdkPart::ApiSamples]);
    let expected = status(
        &home,
        &[
            (SdkPart::HelpFile, home.join("sesdk.chm")),
            (SdkPart::ApiSamples, home.join("API_Samples")),
        ],
    );
    // The home itself.
    assert_eq!(SdkHome::inspect(&home), expected);
    // A folder containing an `SDK` folder.
    assert_eq!(SdkHome::inspect(&base), expected);
    // A path straight to the help file.
    assert_eq!(SdkHome::inspect(&home.join("sesdk.chm")), expected);

    // An already extracted help folder.
    let pages = base.join("pages");
    put(&pages, "toc.hhc", "<ul></ul>");
    put(&pages, "FixtureLib~Widget.html", "<html></html>");
    let got = SdkHome::inspect(&pages);
    assert_eq!(got, status(&pages, &[(SdkPart::ExtractedHelp, pages.clone())]));
    // Extracted help stands in for the help file, so it is not listed as missing.
    assert_eq!(
        got.missing(),
        vec![SdkPart::ApiSamples, SdkPart::Advanced, SdkPart::SamplePrograms]
    );
    assert_eq!(got.lines(ROOT)[1], format!("Found decompiled help pages: {}", pages.display()));

    // A `chm_extract` folder inside the home counts too.
    let with_extract = base.join("with-extract");
    home_with(&with_extract, &[SdkPart::ExtractedHelp]);
    assert_eq!(
        SdkHome::inspect(&with_extract).path(SdkPart::ExtractedHelp),
        Some(with_extract.join("chm_extract").as_path())
    );
    // A folder with only a contents file is not extracted help.
    let half = base.join("half");
    put(&half, "toc.hhc", "<ul></ul>");
    assert!(!SdkHome::inspect(&half).has(SdkPart::ExtractedHelp));
    // Pages without a contents file are extracted help (the index then has no contents).
    let no_toc = base.join("no-toc");
    put(&no_toc, "FixtureLib~Widget.html", "<html></html>");
    assert_eq!(
        SdkHome::inspect(&no_toc),
        status(&no_toc, &[(SdkPart::ExtractedHelp, no_toc.clone())])
    );
}

#[test]
fn names_match_case_insensitively() {
    let base = scratch("case");
    put(&base, "sdk/SESDK.CHM", "x");
    put(&base, "sdk/api_samples/Samples/cs/A/A.cs", "x");
    put(&base, "sdk/ADVANCED/x.txt", "x");
    put(&base, "sdk/sample_programs/A/A.sln", "x");
    let got = SdkHome::inspect(&base);
    // On a case-insensitive file system the exact-case join already finds each part.
    let home = &got.home;
    assert!(home.to_string_lossy().to_ascii_lowercase().ends_with("sdk"));
    assert_eq!(got.missing(), Vec::<SdkPart>::new());
    for part in [SdkPart::HelpFile, SdkPart::ApiSamples, SdkPart::Advanced, SdkPart::SamplePrograms]
    {
        let path = got.path(part).unwrap();
        assert!(path.exists(), "{part:?}");
        assert!(
            path.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case(part.file_name()),
            "{part:?}"
        );
    }
}

#[test]
fn a_missing_path_reports_everything_missing() {
    let nowhere = scratch("nowhere").join("nope");
    assert_eq!(SdkHome::inspect(&nowhere), status(&nowhere, &[]));
}

#[test]
fn lookup_order() {
    let base = scratch("lookup");
    let explicit = base.join("explicit");
    let install = base.join("install");
    let fallback = base.join("fallback");
    fs::create_dir_all(&explicit).unwrap();
    home_with(&install.join("SDK"), &[SdkPart::ApiSamples]);
    home_with(&fallback, &[SdkPart::HelpFile]);

    // Explicit wins, even when empty.
    assert_eq!(
        SdkHome::locate(Some(&explicit), Some(&install), Some(&fallback)),
        SdkLocation::Found { home: explicit.clone(), source: SdkSource::Explicit }
    );
    // A missing explicit path is reported, not skipped.
    let gone = base.join("gone");
    assert_eq!(
        SdkHome::locate(Some(&gone), Some(&install), Some(&fallback)),
        SdkLocation::ExplicitMissing { path: gone.clone() }
    );
    let found = SdkHome::locate(None, Some(&install), Some(&fallback));
    assert_eq!(found.home(), Some(install.join("SDK").as_path()));
    assert_eq!(SdkHome::locate(None, None, None), SdkLocation::NotFound { tried: vec![] });
}

#[test]
fn a_readme_page_is_not_taken_for_extracted_help() {
    let base = scratch("readme-page");
    // A home with a readme page, samples and the real pages in chm_extract.
    let home = base.join("home");
    put(&home, "Readme.html", "<html>invented readme</html>");
    home_with(&home, &[SdkPart::ApiSamples]);
    let pages = home.join("chm_extract");
    put(&pages, "FixtureLib~Widget.html", "<html></html>");
    assert_eq!(
        SdkHome::inspect(&home),
        status(
            &home,
            &[
                (SdkPart::ApiSamples, home.join("API_Samples")),
                (SdkPart::ExtractedHelp, pages.clone()),
            ]
        )
    );
    // A readme page next to another part, without chm_extract: no extracted help.
    let advanced = base.join("advanced");
    put(&advanced, "Readme.html", "<html>invented readme</html>");
    home_with(&advanced, &[SdkPart::Advanced]);
    assert_eq!(
        SdkHome::inspect(&advanced),
        status(&advanced, &[(SdkPart::Advanced, advanced.join("Advanced"))])
    );
    // Reference pages or a contents file make the home itself extracted help.
    let reference = base.join("reference");
    put(&reference, "Readme.html", "<html></html>");
    put(&reference, "FixtureLib~Widget~Spin.html", "<html></html>");
    assert!(SdkHome::inspect(&reference).has(SdkPart::ExtractedHelp));
    let contents = base.join("contents");
    put(&contents, "Intro.html", "<html></html>");
    put(&contents, "toc.hhc", "<ul></ul>");
    assert!(SdkHome::inspect(&contents).has(SdkPart::ExtractedHelp));
    // A folder of topic pages only, named on purpose, still counts (no contents file needed).
    let topics = base.join("topics");
    put(&topics, "Intro.html", "<html></html>");
    put(&topics, "Getting started.htm", "<html></html>");
    assert_eq!(
        SdkHome::inspect(&topics),
        status(&topics, &[(SdkPart::ExtractedHelp, topics.clone())])
    );
}

#[test]
fn an_explicit_folder_of_topic_pages_next_to_a_part_is_extracted_help() {
    let base = scratch("explicit-topics");
    let home = base.join("named");
    put(&home, "Intro.html", "<html><title>Intro</title></html>");
    put(&home, "Getting started.htm", "<html><title>Getting started</title></html>");
    put(&home, "Wobble_Guide.html", "<html><title>Wobble guide</title></html>");
    home_with(&home, &[SdkPart::ApiSamples]);
    // Named explicitly: the pages count whatever else the folder holds.
    assert_eq!(
        SdkHome::inspect_as(&home, SdkSource::Explicit),
        status(
            &home,
            &[
                (SdkPart::ApiSamples, home.join("API_Samples")),
                (SdkPart::ExtractedHelp, home.clone()),
            ]
        )
    );
    // Found by the default lookup, or inspected without a source: the strict rule stays.
    let without_pages = status(&home, &[(SdkPart::ApiSamples, home.join("API_Samples"))]);
    assert_eq!(SdkHome::inspect(&home), without_pages);
    assert_eq!(SdkHome::inspect_as(&home, SdkSource::InstallRoot), without_pages);
    assert_eq!(SdkHome::inspect_as(&home, SdkSource::UserFallback), without_pages);
    // A chm_extract folder still comes first for an explicit folder.
    let pages = home.join("chm_extract");
    put(&pages, "FixtureLib~Widget.html", "<html></html>");
    assert_eq!(
        SdkHome::inspect_as(&home, SdkSource::Explicit).path(SdkPart::ExtractedHelp),
        Some(pages.as_path())
    );
}

#[test]
fn a_readme_only_installation_folder_does_not_hide_the_per_user_sdk() {
    let base = scratch("readme-install");
    let install = base.join("install");
    put(&install.join("SDK"), "Readme.html", "<html>invented readme</html>");
    let user = base.join("user");
    home_with(&user, &[SdkPart::ApiSamples]);
    assert_eq!(
        SdkHome::locate(None, Some(&install), Some(&user)),
        SdkLocation::Found { home: user.clone(), source: SdkSource::UserFallback }
    );
    assert_eq!(
        SdkHome::ignored_fallback(&SdkHome::locate(None, Some(&install), Some(&user)), Some(&user)),
        None
    );
}

/// The state of a candidate home in [`lookup_combinations`].
#[derive(Clone, Copy, Debug)]
enum Candidate {
    /// The folder does not exist.
    Absent,
    /// The folder exists with only a readme (what Solid Edge creates under its installation).
    Empty,
    /// The folder holds a part.
    Parts,
}

#[test]
fn lookup_combinations() {
    use Candidate::{Absent, Empty, Parts};
    let base = scratch("lookup-combinations");
    // (installation SDK, per-user SDK) -> which one is found, and whether the per-user one is
    // reported as ignored.
    let cases = [
        (Absent, Absent, None, false),
        (Absent, Empty, None, false),
        (Absent, Parts, Some(SdkSource::UserFallback), false),
        (Empty, Absent, None, false),
        (Empty, Empty, None, false),
        (Empty, Parts, Some(SdkSource::UserFallback), false),
        (Parts, Absent, Some(SdkSource::InstallRoot), false),
        (Parts, Empty, Some(SdkSource::InstallRoot), false),
        (Parts, Parts, Some(SdkSource::InstallRoot), true),
    ];
    for (i, (install_state, user_state, expected, ignored)) in cases.into_iter().enumerate() {
        let case = base.join(format!("case-{i}"));
        let install = case.join("install");
        let user = case.join("user");
        fs::create_dir_all(&install).unwrap();
        for (state, home, part) in [
            (install_state, install.join("SDK"), SdkPart::ApiSamples),
            (user_state, user.clone(), SdkPart::SamplePrograms),
        ] {
            match state {
                Absent => {}
                Empty => put(&home, "Readme.txt", "x"),
                Parts => home_with(&home, &[part]),
            }
        }
        let got = SdkHome::locate(None, Some(&install), Some(&user));
        let want = match expected {
            Some(SdkSource::InstallRoot) => {
                SdkLocation::Found { home: install.join("SDK"), source: SdkSource::InstallRoot }
            }
            Some(source) => SdkLocation::Found { home: user.clone(), source },
            None => SdkLocation::NotFound { tried: vec![install.join("SDK"), user.clone()] },
        };
        assert_eq!(got, want, "case {i}: {install_state:?} / {user_state:?}");
        assert_eq!(
            SdkHome::ignored_fallback(&got, Some(&user)),
            ignored.then(|| user.clone()),
            "case {i}"
        );
    }
}

#[test]
fn sample_roots_of_a_home() {
    let home = scratch("roots");
    home_with(&home, &[SdkPart::ApiSamples, SdkPart::SamplePrograms]);
    assert_eq!(
        sample_roots(&SdkHome::inspect(&home)),
        vec![
            SampleRoot {
                kind: SampleRootKind::ApiSamples,
                path: home.join("API_Samples").join("Samples"),
            },
            SampleRoot { kind: SampleRootKind::SamplePrograms, path: home.join("Sample_Programs") },
        ]
    );
    let empty = scratch("roots-empty");
    assert_eq!(sample_roots(&SdkHome::inspect(&empty)), vec![]);
}

// ---------------------------------------------------------------------------------------------
// Help decompile cache, with an injected decompiler
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod decompile {
    use std::cell::Cell;
    use std::fs::{self, File};
    use std::path::{Path, PathBuf};
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, UNIX_EPOCH};

    use se_index::help::{list_pages, read_toc};
    use se_index::sdk::{
        CACHE_FORMAT, CACHE_MARKER, DECOMPILE_RETRIES, SdkError, cache_key, cached_decompile,
        contents_file, decompile_help, decompile_help_with, listed_files, listed_pages,
    };

    #[cfg(unix)]
    use super::support::{mkfifo, within};
    use super::support::{put, scratch};

    /// A stand-in decompiler: writes two invented pages and a contents file into `out`.
    fn fake(calls: &Cell<u32>) -> impl FnMut(&Path, &Path) -> Result<(), SdkError> + '_ {
        move |_chm, out| {
            calls.set(calls.get().saturating_add(1));
            put(out, "toc.hhc", "<ul><li><object type=\"text/sitemap\"></object></li></ul>");
            put(out, "FixtureLib~Widget.html", "<html><title>Widget</title></html>");
            put(out, "FixtureLib~Widget~Spin.html", "<html><title>Spin</title></html>");
            Ok(())
        }
    }

    /// The pages [`fake`] writes, as the help file's directory lists them.
    const FAKE_PAGES: [&str; 2] = ["/FixtureLib~Widget.html", "/FixtureLib~Widget~Spin.html"];

    /// An `ENCINT`: 7 bits per byte, most significant group first.
    fn encint(mut value: u64) -> Vec<u8> {
        let mut groups = vec![(value & 0x7F) as u8];
        value >>= 7;
        while value > 0 {
            groups.push((value & 0x7F) as u8 | 0x80);
            value >>= 7;
        }
        groups.reverse();
        groups
    }

    /// A minimal compiled help file whose directory lists `names` (plus a few non-page entries),
    /// split over listing chunks of `chunk` bytes, with an index chunk first. Nothing else is in
    /// it: only the directory is ever read.
    #[allow(clippy::arithmetic_side_effects)]
    fn chm_bytes(names: &[&str], chunk: usize) -> Vec<u8> {
        let mut all: Vec<&str> = vec!["/", "/#SYSTEM", "/toc.hhc", "/images/", "/images/a.gif"];
        all.extend_from_slice(names);
        let mut chunks: Vec<Vec<u8>> = vec![{
            let mut index = b"PMGI".to_vec();
            index.resize(chunk, 0);
            index
        }];
        let mut entries = Vec::new();
        let flush = |entries: &mut Vec<u8>, chunks: &mut Vec<Vec<u8>>| {
            let mut c = b"PMGL".to_vec();
            let free = chunk - 20 - entries.len();
            c.extend_from_slice(&(free as u32).to_le_bytes());
            c.extend_from_slice(&0u32.to_le_bytes());
            c.extend_from_slice(&(-1i32).to_le_bytes());
            c.extend_from_slice(&(-1i32).to_le_bytes());
            c.append(entries);
            c.resize(chunk, 0);
            chunks.push(c);
        };
        for name in all {
            let mut entry = encint(name.len() as u64);
            entry.extend_from_slice(name.as_bytes());
            entry.extend(encint(0));
            entry.extend(encint(1000));
            entry.extend(encint(300));
            if 20 + entries.len() + entry.len() > chunk {
                flush(&mut entries, &mut chunks);
            }
            entries.extend(entry);
        }
        flush(&mut entries, &mut chunks);
        let mut itsp = b"ITSP".to_vec();
        itsp.extend_from_slice(&1u32.to_le_bytes());
        itsp.extend_from_slice(&84u32.to_le_bytes());
        itsp.extend_from_slice(&10u32.to_le_bytes());
        itsp.extend_from_slice(&(chunk as u32).to_le_bytes());
        itsp.resize(44, 0);
        itsp.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
        itsp.resize(84, 0);
        for c in &chunks {
            itsp.extend_from_slice(c);
        }
        let mut file = b"ITSF".to_vec();
        file.extend_from_slice(&3u32.to_le_bytes());
        file.extend_from_slice(&96u32.to_le_bytes());
        file.resize(72, 0);
        file.extend_from_slice(&96u64.to_le_bytes());
        file.extend_from_slice(&(itsp.len() as u64).to_le_bytes());
        file.resize(96, 0);
        file.extend(itsp);
        file
    }

    /// Write a help file listing `names` to `dir/help.chm` with the modified time `seconds`.
    fn listing_chm(dir: &Path, names: &[&str], seconds: u64) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join("help.chm");
        fs::write(&path, chm_bytes(names, 512)).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH.checked_add(Duration::from_secs(seconds)).unwrap()).unwrap();
        path
    }

    /// The cache folder name of a help file from [`listing_chm`] written with `seconds`.
    fn key_for(help: &Path, seconds: u64) -> String {
        format!("help-{}-{seconds}-000000000", fs::metadata(help).unwrap().len())
    }

    /// The names in a cache root, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// The folders in a cache root.
    #[cfg(windows)]
    fn folders(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().path().is_dir()).count()
    }

    fn chm(dir: &Path, text: &str, seconds: u64) -> std::path::PathBuf {
        let path = dir.join("help.chm");
        fs::write(&path, text).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH.checked_add(Duration::from_secs(seconds)).unwrap()).unwrap();
        path
    }

    #[test]
    fn the_cache_key_comes_from_size_and_modified_time() {
        let dir = scratch("key");
        let path = chm(&dir, "13 bytes long", 1_700_000_000);
        assert_eq!(cache_key(&path).unwrap(), "help-13-1700000000-000000000");
    }

    #[test]
    fn decompiles_once_and_reuses_the_cache() {
        let dir = scratch("cache");
        let help = listing_chm(&dir, &FAKE_PAGES, 1_700_000_000);
        let key = key_for(&help, 1_700_000_000);
        let cache = dir.join("cache");
        let calls = Cell::new(0);

        let out = decompile_help_with(&help, &cache, fake(&calls)).unwrap();
        assert_eq!(out, cache.join(&key));
        assert_eq!(calls.get(), 1);
        assert!(out.join(CACHE_MARKER).is_file());
        assert_eq!(list_pages(&out).unwrap().len(), 2);
        let toc = contents_file(&out).unwrap();
        assert_eq!(toc, out.join("toc.hhc"));
        read_toc(&toc).unwrap();
        // Only the finished folder and its lock file are left in the cache root.
        assert_eq!(names(&cache), vec![key.clone(), format!("{key}.lock")]);
        let marker = fs::read_to_string(out.join(CACHE_MARKER)).unwrap();
        assert_eq!(
            marker,
            format!(
                "{CACHE_FORMAT}\n{key}\n2 pages\nsource {}\n",
                fs::canonicalize(&help).unwrap().display()
            )
        );
        assert_eq!(cached_decompile(&help, &cache), Some(out.clone()));

        // Unchanged file: the cache is reused and the decompiler not called.
        assert_eq!(decompile_help_with(&help, &cache, fake(&calls)).unwrap(), out);
        assert_eq!(calls.get(), 1);

        // Changed file: a new key, decompiled again.
        let help = listing_chm(&dir, &FAKE_PAGES[..1], 1_700_000_100);
        let again = decompile_help_with(&help, &cache, fake(&calls)).unwrap();
        assert_eq!(again, cache.join(key_for(&help, 1_700_000_100)));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn an_incomplete_cache_is_rebuilt() {
        let dir = scratch("incomplete");
        let help = listing_chm(&dir, &FAKE_PAGES, 1_700_000_000);
        let cache = dir.join("cache");
        let target = cache.join(key_for(&help, 1_700_000_000));
        put(&target, "leftover.html", "half written");
        let calls = Cell::new(0);
        let out = decompile_help_with(&help, &cache, fake(&calls)).unwrap();
        assert_eq!(out, target);
        assert_eq!(calls.get(), 1);
        assert!(!target.join("leftover.html").exists());
        assert!(target.join(CACHE_MARKER).is_file());
    }

    #[test]
    fn the_directory_lists_top_level_pages_across_chunks() {
        let dir = scratch("listing");
        // Enough names for several 512-byte chunks, in mixed case and both extensions.
        let many: Vec<String> = (0..40).map(|i| format!("/Gizmo~Part{i:02}.html")).collect();
        let mut names: Vec<&str> = many.iter().map(String::as_str).collect();
        names.extend(["/Upper.HTM", "/sub/Inner.html", "/notes.txt"]);
        let help = listing_chm(&dir, &names, 1_700_000_000);
        let files = listed_files(&help).unwrap();
        assert_eq!(files.len(), 5 + 43);
        let pages = listed_pages(&help).unwrap();
        assert_eq!(pages.len(), 41);
        assert_eq!(pages[0], "Gizmo~Part00.html");
        assert_eq!(pages[39], "Gizmo~Part39.html");
        assert_eq!(pages[40], "Upper.HTM");

        // Not compiled help, or a directory pointing outside the file: refused, never a panic.
        let text = chm(&dir, "invented", 1_700_000_000);
        assert!(matches!(listed_pages(&text), Err(SdkError::NotRecognised { .. })));
        let mut cut = chm_bytes(&FAKE_PAGES, 512);
        cut.truncate(200);
        let cut_path = dir.join("cut.chm");
        fs::write(&cut_path, cut).unwrap();
        let err = listed_pages(&cut_path).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "{} is not a Solid Edge SDK source: its directory of files cannot be read: the \
                 directory lies outside the file or is too large",
                cut_path.display()
            )
        );
    }

    /// A decompiler that leaves out `/FixtureLib~Widget~Spin.html` on its first `short` runs.
    fn flaky(
        calls: &Cell<u32>,
        short: u32,
    ) -> impl FnMut(&Path, &Path) -> Result<(), SdkError> + '_ {
        move |_chm, out| {
            calls.set(calls.get().saturating_add(1));
            put(out, "toc.hhc", "<ul></ul>");
            put(out, "FixtureLib~Widget.html", "<html><title>Widget</title></html>");
            if calls.get() > short {
                put(out, "FixtureLib~Widget~Spin.html", "<html><title>Spin</title></html>");
            }
            Ok(())
        }
    }

    #[test]
    fn a_short_decompile_is_retried_and_never_published() {
        let dir = scratch("short-output");
        let help = listing_chm(&dir, &FAKE_PAGES, 1_700_000_000);
        let key = key_for(&help, 1_700_000_000);
        let cache = dir.join("cache");

        // Always one page short: three attempts, then the typed error; nothing cached.
        let calls = Cell::new(0);
        let err = decompile_help_with(&help, &cache, flaky(&calls, u32::MAX)).unwrap_err();
        assert_eq!(DECOMPILE_RETRIES, 2);
        assert_eq!(calls.get(), 3);
        assert!(
            matches!(
                &err,
                SdkError::IncompleteDecompile { expected: 2, found: 1, path_limit: false, .. }
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!(
                "decompiling {} wrote only 1 of the 2 pages it lists, also when tried again",
                help.display()
            )
        );
        assert_eq!(names(&cache), vec![format!("{key}.lock")]);
        assert_eq!(cached_decompile(&help, &cache), None);

        // Short once, complete on the second attempt: published once, complete.
        let calls = Cell::new(0);
        let out = decompile_help_with(&help, &cache, flaky(&calls, 1)).unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(out, cache.join(&key));
        assert_eq!(list_pages(&out).unwrap().len(), 2);
        assert_eq!(names(&cache), vec![key.clone(), format!("{key}.lock")]);
        // And reused from then on.
        let calls = Cell::new(0);
        assert_eq!(decompile_help_with(&help, &cache, flaky(&calls, 0)).unwrap(), out);
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn pages_lost_to_the_path_limit_are_not_retried() {
        let dir = scratch("path-limit");
        // A page name so long that no folder path leaves room for it.
        let long = format!("/Gizmo~{}.html", "x".repeat(250));
        let help = listing_chm(&dir, &[FAKE_PAGES[0], &long], 1_700_000_000);
        let cache = dir.join("cache");
        let calls = Cell::new(0);
        let err = decompile_help_with(&help, &cache, flaky(&calls, u32::MAX)).unwrap_err();
        assert_eq!(calls.get(), 1);
        assert!(
            matches!(
                &err,
                SdkError::IncompleteDecompile {
                    expected: 2,
                    found: 1,
                    path_limit: true,
                    names_too_long: true,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().ends_with(
            "the help file holds page names too long for hh.exe to write under any folder (its \
             limit is 257 characters for the whole path), so a shorter help cache path cannot \
             help"
        ));
    }

    #[test]
    fn a_shorter_cache_path_is_advised_only_when_it_would_help() {
        let dir = scratch("path-limit-fixable");
        // 211 characters: too long under this deep cache folder, short enough under a drive root.
        let long = format!("/Gizmo~{}.html", "x".repeat(200));
        let help = listing_chm(&dir, &[FAKE_PAGES[0], &long], 1_700_000_000);
        let cache = dir.join("cache");
        let calls = Cell::new(0);
        let err = decompile_help_with(&help, &cache, flaky(&calls, u32::MAX)).unwrap_err();
        assert_eq!(calls.get(), 1);
        assert!(
            matches!(
                &err,
                SdkError::IncompleteDecompile { path_limit: true, names_too_long: false, .. }
            ),
            "{err:?}"
        );
        assert!(err.to_string().ends_with(
            "the others' paths would be longer than the 257 characters hh.exe can write, so use a \
             help cache folder with a shorter path"
        ));
    }

    #[test]
    fn path_lengths_are_measured_on_the_names_as_listed() {
        let dir = scratch("path-limit-case");
        // Each dotted capital I is one UTF-16 unit but lowercases to two: 111 units as listed
        // (fits under this cache folder), 211 lowercased (would not). The page is missing for a
        // reason other than its length, so the decompile is retried.
        let name = format!("/Gizmo~{}.html", "\u{130}".repeat(100));
        assert_eq!(name[1..].encode_utf16().count(), 111);
        assert_eq!(name[1..].to_lowercase().encode_utf16().count(), 211);
        let help = listing_chm(&dir, &[FAKE_PAGES[0], &name], 1_700_000_000);
        let cache = dir.join("cache");
        let calls = Cell::new(0);
        let err = decompile_help_with(&help, &cache, flaky(&calls, u32::MAX)).unwrap_err();
        assert_eq!(calls.get(), 3);
        assert!(matches!(&err, SdkError::IncompleteDecompile { path_limit: false, .. }), "{err:?}");
    }

    #[test]
    fn an_attempt_that_writes_no_pages_is_retried() {
        let dir = scratch("empty-attempt");
        let help = listing_chm(&dir, &FAKE_PAGES, 1_700_000_000);
        let cache = dir.join("cache");
        let calls = Cell::new(0u32);
        // Nothing at all on the first run, everything on the second.
        let out = decompile_help_with(&help, &cache, |_, out| {
            calls.set(calls.get().saturating_add(1));
            if calls.get() > 1 {
                put(out, "toc.hhc", "<ul></ul>");
                put(out, "FixtureLib~Widget.html", "<html></html>");
                put(out, "FixtureLib~Widget~Spin.html", "<html></html>");
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(list_pages(&out).unwrap().len(), 2);
        // Every page but no contents file: never cached, and not retried (nothing is missing).
        let other = scratch("empty-attempt-no-toc");
        let help = listing_chm(&other, &FAKE_PAGES, 1_700_000_000);
        let calls = Cell::new(0u32);
        let err = decompile_help_with(&help, &other.join("cache"), |_, out| {
            calls.set(calls.get().saturating_add(1));
            put(out, "FixtureLib~Widget.html", "<html></html>");
            put(out, "FixtureLib~Widget~Spin.html", "<html></html>");
            Ok(())
        })
        .unwrap_err();
        assert_eq!(calls.get(), 1);
        assert!(matches!(err, SdkError::DecompileEmpty { .. }), "{err:?}");
        assert_eq!(cached_decompile(&help, &other.join("cache")), None);
    }

    #[test]
    fn a_different_help_file_with_the_same_key_is_decompiled_again() {
        let dir = scratch("same-key");
        // Two help files with the same size and modified time, so the same cache key.
        let first = listing_chm(&dir.join("one"), &FAKE_PAGES, 1_700_000_000);
        let second = listing_chm(&dir.join("two"), &FAKE_PAGES, 1_700_000_000);
        assert_eq!(cache_key(&first).unwrap(), cache_key(&second).unwrap());
        let cache = dir.join("cache");
        let calls = Cell::new(0);
        let out = decompile_help_with(&first, &cache, fake(&calls)).unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(cached_decompile(&first, &cache), Some(out.clone()));
        // The other file does not reuse the first one's cache.
        assert_eq!(cached_decompile(&second, &cache), None);
        assert_eq!(decompile_help_with(&second, &cache, fake(&calls)).unwrap(), out);
        assert_eq!(calls.get(), 2);
        // The cache now belongs to the second file; the first is decompiled again when asked.
        assert_eq!(cached_decompile(&first, &cache), None);
        assert_eq!(decompile_help_with(&second, &cache, fake(&calls)).unwrap(), out);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_cache_of_an_older_version_is_rebuilt() {
        let dir = scratch("old-marker");
        let help = listing_chm(&dir, &FAKE_PAGES, 1_700_000_000);
        let cache = dir.join("cache");
        let target = cache.join(key_for(&help, 1_700_000_000));
        // What the previous version wrote: a short folder with its marker.
        put(&target, "FixtureLib~Widget.html", "<html></html>");
        put(&target, "toc.hhc", "<ul></ul>");
        put(&target, CACHE_MARKER, "complete decompile of an older version\n");
        assert_eq!(cached_decompile(&help, &cache), None);
        let calls = Cell::new(0);
        let out = decompile_help_with(&help, &cache, fake(&calls)).unwrap();
        assert_eq!(out, target);
        assert_eq!(calls.get(), 1);
        assert_eq!(list_pages(&out).unwrap().len(), 2);
        assert!(fs::read_to_string(out.join(CACHE_MARKER)).unwrap().starts_with(CACHE_FORMAT));
    }

    #[test]
    fn an_empty_or_failed_decompile_leaves_nothing() {
        let dir = scratch("empty-output");
        let help = chm(&dir, "invented", 1_700_000_000);
        let cache = dir.join("cache");

        let err = decompile_help_with(&help, &cache, |_, _| Ok(())).unwrap_err();
        assert!(matches!(&err, SdkError::DecompileEmpty { chm } if *chm == help), "{err:?}");
        assert_eq!(names(&cache), vec!["help-8-1700000000-000000000.lock"]);

        // Pages without a contents file are not enough either.
        let err = decompile_help_with(&help, &cache, |_, out| {
            put(out, "FixtureLib~Widget.html", "<html></html>");
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(err, SdkError::DecompileEmpty { .. }), "{err:?}");
        assert_eq!(names(&cache), vec!["help-8-1700000000-000000000.lock"]);

        let err = decompile_help_with(&help, &cache, |chm, _| {
            Err(SdkError::DecompileFailed { chm: chm.to_path_buf(), status: "exit code: 1".into() })
        })
        .unwrap_err();
        assert!(matches!(err, SdkError::DecompileFailed { .. }), "{err:?}");
        assert_eq!(names(&cache), vec!["help-8-1700000000-000000000.lock"]);
    }

    #[test]
    fn a_missing_help_file_is_an_io_error() {
        let dir = scratch("missing-chm");
        let called = Cell::new(false);
        let err = decompile_help_with(&dir.join("nope.chm"), &dir.join("cache"), |_, _| {
            called.set(true);
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(err, SdkError::Io { .. }), "{err:?}");
        assert!(!called.get());
        assert!(!dir.join("cache").exists());
    }

    /// The real wrapper checks the file before running `hh.exe`.
    #[cfg(windows)]
    #[test]
    fn the_windows_wrapper_reports_a_missing_help_file() {
        let dir = scratch("missing-chm-hh");
        let err = decompile_help(&dir.join("nope.chm"), &dir.join("cache")).unwrap_err();
        assert!(matches!(err, SdkError::Io { .. }), "{err:?}");
    }

    /// Writes the fake pages after a pause, counting calls, so concurrent callers overlap.
    fn slow_fake(
        calls: &AtomicUsize,
        pause: Duration,
    ) -> impl FnMut(&Path, &Path) -> Result<(), SdkError> + '_ {
        move |_chm, out| {
            calls.fetch_add(1, Ordering::SeqCst);
            thread::sleep(pause);
            put(out, "toc.hhc", "<ul></ul>");
            put(out, "FixtureLib~Widget.html", "<html><title>Widget</title></html>");
            Ok(())
        }
    }

    #[test]
    fn concurrent_callers_decompile_once() {
        let dir = scratch("concurrent");
        let help = listing_chm(&dir, &FAKE_PAGES[..1], 1_700_000_000);
        let key = key_for(&help, 1_700_000_000);
        let cache = dir.join("cache");
        let calls = AtomicUsize::new(0);
        let start = Barrier::new(8);
        let results: Vec<PathBuf> = thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        decompile_help_with(
                            &help,
                            &cache,
                            slow_fake(&calls, Duration::from_millis(100)),
                        )
                        .unwrap()
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let expected = cache.join(&key);
        assert!(results.iter().all(|r| *r == expected), "{results:?}");
        assert!(expected.join(CACHE_MARKER).is_file());
        assert_eq!(names(&cache), vec![key.clone(), format!("{key}.lock")]);
    }

    #[test]
    fn a_published_folder_always_holds_the_marker() {
        let dir = scratch("published");
        let help = listing_chm(&dir, &FAKE_PAGES[..1], 1_700_000_000);
        let cache = dir.join("cache");
        let target = cache.join(key_for(&help, 1_700_000_000));
        let calls = AtomicUsize::new(0);
        let done = AtomicBool::new(false);
        let (seen, out) = thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let mut seen = 0usize;
                while !done.load(Ordering::SeqCst) {
                    if target.exists() {
                        assert!(target.join(CACHE_MARKER).is_file(), "published without marker");
                        seen = seen.saturating_add(1);
                    }
                }
                seen
            });
            let out =
                decompile_help_with(&help, &cache, slow_fake(&calls, Duration::from_millis(200)))
                    .unwrap();
            // Give the watcher a look at the published folder before stopping it.
            thread::sleep(Duration::from_millis(50));
            done.store(true, Ordering::SeqCst);
            (watcher.join().unwrap(), out)
        });
        assert_eq!(out, target);
        assert!(seen > 0, "the watcher never saw the published folder");
    }

    #[test]
    fn a_help_file_changed_during_the_decompile_is_not_published() {
        let dir = scratch("changed-during");
        let help = chm(&dir, "invented", 1_700_000_000);
        let cache = dir.join("cache");
        let err = decompile_help_with(&help, &cache, |chm, out| {
            put(out, "toc.hhc", "<ul></ul>");
            put(out, "FixtureLib~Widget.html", "<html></html>");
            // A new version arrives while the decompiler runs: another size.
            fs::write(chm, "invented, but newer").unwrap();
            Ok(())
        })
        .unwrap_err();
        assert!(matches!(&err, SdkError::SourceChanged { path } if *path == help), "{err:?}");
        // Nothing published, staging removed; only the old key's lock file remains.
        assert_eq!(names(&cache), vec!["help-8-1700000000-000000000.lock"]);
    }

    #[test]
    fn a_help_file_changed_while_waiting_for_the_lock_is_not_used() {
        let dir = scratch("changed-waiting");
        let help = chm(&dir, "invented", 1_700_000_000);
        let cache = dir.join("cache");
        fs::create_dir_all(&cache).unwrap();
        // Another caller holds the lock for this key.
        let held = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(cache.join("help-8-1700000000-000000000.lock"))
            .unwrap();
        held.lock().unwrap();
        let calls = AtomicUsize::new(0);
        let result = thread::scope(|scope| {
            let waiter = scope
                .spawn(|| decompile_help_with(&help, &cache, slow_fake(&calls, Duration::ZERO)));
            // Let the waiter block on the lock, then change the file and release the lock.
            thread::sleep(Duration::from_millis(300));
            fs::write(&help, "invented, but newer").unwrap();
            drop(held);
            waiter.join().unwrap()
        });
        let err = result.unwrap_err();
        assert!(matches!(&err, SdkError::SourceChanged { path } if *path == help), "{err:?}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(names(&cache), vec!["help-8-1700000000-000000000.lock"]);
    }

    /// A pipe named like a help file is refused without being opened (opening it would block, so
    /// the call runs under a ten-second guard).
    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_a_help_file() {
        let dir = scratch("fifo-chm");
        let fifo = dir.join("help.chm");
        mkfifo(&fifo);
        let cache = dir.join("cache");
        let err = within(move || decompile_help_with(&fifo, &cache, |_, _| Ok(())).unwrap_err());
        assert!(matches!(err, SdkError::NotRecognised { .. }), "{err:?}");
    }

    /// `hh.exe` exits 0 on a file that is not compiled help and writes nothing; that must come
    /// back as an empty decompile, not success.
    #[cfg(windows)]
    #[test]
    fn hh_on_a_bad_file_is_an_empty_decompile() {
        let windows = std::env::var_os("SystemRoot").map(std::path::PathBuf::from);
        if !windows.is_some_and(|w| w.join("hh.exe").is_file()) {
            // No help tool on this machine (some server images lack it); nothing to observe.
            return;
        }
        let dir = scratch("hh-bad");
        let bad = dir.join("bad file.chm");
        fs::write(&bad, "not compiled help").unwrap();
        let err = decompile_help(&bad, &dir.join("cache dir")).unwrap_err();
        assert!(matches!(err, SdkError::DecompileEmpty { .. }), "{err:?}");
        assert_eq!(folders(&dir.join("cache dir")), 0);
    }

    #[cfg(not(windows))]
    #[test]
    fn decompile_needs_windows() {
        let dir = scratch("unsupported");
        let help = chm(&dir, "invented", 1_700_000_000);
        let err = decompile_help(&help, &dir.join("cache")).unwrap_err();
        assert!(matches!(err, SdkError::Unsupported { .. }), "{err:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Sample-programs walker
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod programs {
    use std::collections::BTreeMap;
    use std::fs;

    use se_index::help::{
        MAX_SAMPLE_BYTES, ProgramLanguage, SampleSkipReason, SkippedSample, read_sample_programs,
    };

    #[cfg(unix)]
    use super::support::{mkfifo, within};
    use super::support::{put, scratch};

    #[test]
    fn reads_sources_and_skips_the_rest() {
        let root = scratch("programs");
        put(&root, "Alpha/Alpha.sln", "invented");
        put(&root, "Alpha/src/Main.cs", "class Main {}");
        put(&root, "Alpha/src/Main.Designer.cs", "generated");
        put(&root, "Alpha/Properties/AssemblyInfo.cs", "generated");
        put(&root, "Alpha/bin/Debug/Main.cs", "copied output");
        put(&root, "Alpha/obj/x.cs", "x");
        put(&root, "Beta/Module1.vb", "Module M\r\nEnd Module");
        put(&root, "Beta/.vs/state.cs", "x");
        put(&root, "Beta/Interops/Wrapper.cs", "x");
        put(&root, "Gamma/native/Spinner.cpp", "int main() { return 0; }");
        put(&root, "Gamma/native/Spinner.h", "#pragma once");
        put(&root, "Gamma/native/resource.h", "#define X 1");
        put(&root, "Gamma/native/Release/x.cpp", "x");
        put(&root, "Gamma/legacy/Form1.frm", "VERSION 5.00");
        put(&root, "Gamma/legacy/Wobble.bas", "Attribute VB_Name");
        put(&root, "Gamma/legacy/Thing.cls", "VERSION 1.0 CLASS");
        put(&root, "Loose.cs", "outside any project");
        put(&root, "Gamma/readme.txt", "not a source, ignored silently");
        // Windows-1252 text, UTF-16 text, and a binary file with a source extension.
        fs::write(root.join("Beta/Latin.vb"), b"' caf\xE9 \x93quoted\x94").unwrap();
        fs::write(root.join("Beta/Wide.vb"), b"\xFF\xFEh\0i\0").unwrap();
        fs::write(root.join("Beta/Fake.vb"), b"MZ\x90\0\x03\0").unwrap();
        // One byte over the cap.
        let big = vec![b'a'; usize::try_from(MAX_SAMPLE_BYTES).unwrap() + 1];
        fs::write(root.join("Beta/Big.vb"), big).unwrap();

        let set = read_sample_programs(&root).unwrap();
        let files: Vec<(ProgramLanguage, &str, &str, &str)> = set
            .files
            .iter()
            .map(|f| (f.language, f.project.as_str(), f.relative_path.as_str(), f.source.as_str()))
            .collect();
        assert_eq!(
            files,
            vec![
                (ProgramLanguage::CSharp, "Alpha", "src/Main.cs", "class Main {}"),
                (
                    ProgramLanguage::VisualBasic,
                    "Beta",
                    "Latin.vb",
                    "' caf\u{e9} \u{201C}quoted\u{201D}"
                ),
                (ProgramLanguage::VisualBasic, "Beta", "Module1.vb", "Module M\r\nEnd Module"),
                (ProgramLanguage::VisualBasic, "Beta", "Wide.vb", "hi"),
                (ProgramLanguage::VisualBasic6, "Gamma", "legacy/Form1.frm", "VERSION 5.00"),
                (ProgramLanguage::VisualBasic6, "Gamma", "legacy/Thing.cls", "VERSION 1.0 CLASS"),
                (ProgramLanguage::VisualBasic6, "Gamma", "legacy/Wobble.bas", "Attribute VB_Name"),
                (ProgramLanguage::Cpp, "Gamma", "native/Spinner.cpp", "int main() { return 0; }"),
                (ProgramLanguage::Cpp, "Gamma", "native/Spinner.h", "#pragma once"),
            ]
        );
        let skip = |path: &str, reason| SkippedSample { path: path.into(), reason };
        let mut skipped = set.skipped.clone();
        skipped.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            skipped,
            vec![
                skip("Alpha/Properties/AssemblyInfo.cs", SampleSkipReason::Generated),
                skip("Alpha/bin", SampleSkipReason::BuildOutput),
                skip("Alpha/obj", SampleSkipReason::BuildOutput),
                skip("Alpha/src/Main.Designer.cs", SampleSkipReason::Generated),
                skip("Beta/.vs", SampleSkipReason::BuildOutput),
                skip(
                    "Beta/Big.vb",
                    SampleSkipReason::TooLarge {
                        size: MAX_SAMPLE_BYTES + 1,
                        limit: MAX_SAMPLE_BYTES
                    }
                ),
                skip("Beta/Fake.vb", SampleSkipReason::NotText),
                skip("Beta/Interops", SampleSkipReason::BuildOutput),
                skip("Gamma/native/Release", SampleSkipReason::BuildOutput),
                skip("Gamma/native/resource.h", SampleSkipReason::Generated),
                skip("Loose.cs", SampleSkipReason::OutsideProject),
            ]
        );
        assert_eq!(
            set.skipped_by_reason(),
            BTreeMap::from([
                ("build output", 5),
                ("generated", 3),
                ("not text", 1),
                ("outside a project", 1),
                ("too large", 1),
            ])
        );
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        assert!(read_sample_programs(&scratch("programs-missing").join("nope")).is_err());
    }

    /// A pipe named like a source file is skipped without being opened; opening it would block
    /// for ever (no writer ever comes), so the readers run under a ten-second guard.
    #[cfg(unix)]
    #[test]
    fn pipes_named_like_sources_are_skipped() {
        let root = scratch("programs-fifo");
        put(&root, "Alpha/Alpha.sln", "invented");
        put(&root, "Alpha/Real.cs", "class Real {}");
        mkfifo(&root.join("Alpha/Pipe.cs"));
        let walked = root.clone();
        let set = within(move || read_sample_programs(&walked).unwrap());
        let files: Vec<&str> = set.files.iter().map(|f| f.relative_path.as_str()).collect();
        assert_eq!(files, vec!["Real.cs"]);
        assert_eq!(
            set.skipped,
            vec![SkippedSample {
                path: "Alpha/Pipe.cs".into(),
                reason: SampleSkipReason::NotAFile
            }]
        );

        // The API samples reader skips it the same way.
        let samples = scratch("samples-fifo");
        put(&samples, "cs/Spin/Spin.cs", "class Spin {}");
        mkfifo(&samples.join("cs/Spin/Pipe.cs"));
        let set = within(move || se_index::help::read_samples(&samples).unwrap());
        assert_eq!(set.files.len(), 1);
        assert_eq!(
            set.skipped,
            vec![SkippedSample {
                path: "cs/Spin/Pipe.cs".into(),
                reason: SampleSkipReason::NotAFile
            }]
        );
    }
}
