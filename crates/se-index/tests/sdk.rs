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
    fs::create_dir_all(install.join("SDK")).unwrap();
    fs::create_dir_all(&fallback).unwrap();

    // Explicit wins.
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
    // Then the install root's SDK folder.
    let found = SdkHome::locate(None, Some(&install), Some(&fallback));
    assert_eq!(
        found,
        SdkLocation::Found { home: install.join("SDK"), source: SdkSource::InstallRoot }
    );
    assert_eq!(found.home(), Some(install.join("SDK").as_path()));
    // Then the fallback when the install root has no SDK folder.
    let bare = base.join("bare-install");
    fs::create_dir_all(&bare).unwrap();
    assert_eq!(
        SdkHome::locate(None, Some(&bare), Some(&fallback)),
        SdkLocation::Found { home: fallback.clone(), source: SdkSource::UserFallback }
    );
    // Nothing.
    let no_fallback = base.join("no-fallback");
    let none = SdkHome::locate(None, Some(&bare), Some(&no_fallback));
    assert_eq!(none, SdkLocation::NotFound { tried: vec![bare.join("SDK"), no_fallback.clone()] });
    assert_eq!(none.home(), None);
    assert_eq!(SdkHome::locate(None, None, None), SdkLocation::NotFound { tried: vec![] });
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
