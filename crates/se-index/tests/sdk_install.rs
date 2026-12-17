// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests for recognising and installing SDK sources. Every archive, folder and help file is built
//! at test time in a scratch folder from invented content (no archive or help file is committed);
//! expected values are written by hand.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use se_index::sdk::{
    HomeChoice, HomeReason, INSTALL_LOCK, InstallOptions, InstallReport, MAX_ARCHIVE_ENTRIES,
    MAX_CENTRAL_DIRECTORY_BYTES, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES, PlacedPart, SdkError, SdkHome,
    SdkPart, SkippedPart, SourceKind, UnsafeReason, choose_home, choose_home_with, identify_source,
    install_sources,
};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
#[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
mod support {
    use super::*;

    /// A fresh, empty scratch folder under the target directory.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sdk-install").join(name);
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

    /// A help file stand-in: the compiled-help magic followed by invented text.
    pub(crate) fn fake_chm(text: &str) -> Vec<u8> {
        let mut bytes = b"ITSF".to_vec();
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    /// One entry of a hand-built zip archive.
    #[derive(Clone)]
    pub(crate) struct Raw {
        pub name: String,
        pub data: Vec<u8>,
        /// The uncompressed size written into the headers (defaults to the real size).
        pub declared: Option<u32>,
        /// Deflate the data (as stored deflate blocks) instead of storing it.
        pub deflate: bool,
        /// Unix mode for the external attributes (marks the entry as made on Unix).
        pub unix_mode: Option<u32>,
        pub flags: u16,
        pub method: Option<u16>,
    }

    pub(crate) fn file(name: &str, data: &[u8]) -> Raw {
        Raw {
            name: name.into(),
            data: data.to_vec(),
            declared: None,
            deflate: false,
            unix_mode: None,
            flags: 0,
            method: None,
        }
    }

    pub(crate) fn folder(name: &str) -> Raw {
        file(name, b"")
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    /// Deflate as a sequence of stored blocks: a valid deflate stream without a compressor.
    fn stored_deflate(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let chunks: Vec<&[u8]> =
            if data.is_empty() { vec![&[]] } else { data.chunks(65_535).collect() };
        let last = chunks.len() - 1;
        for (i, chunk) in chunks.iter().enumerate() {
            out.push(u8::from(i == last));
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
        out
    }

    /// Build a zip archive from raw entries, headers written by hand so hostile names, sizes and
    /// attributes can be expressed.
    pub(crate) fn zip_bytes(entries: &[Raw]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for entry in entries {
            let offset = out.len() as u32;
            let payload =
                if entry.deflate { stored_deflate(&entry.data) } else { entry.data.clone() };
            let method = entry.method.unwrap_or(if entry.deflate { 8 } else { 0 });
            let crc = crc32(&entry.data);
            let size = entry.declared.unwrap_or(entry.data.len() as u32);
            let name = entry.name.as_bytes();
            let common = |buf: &mut Vec<u8>| {
                buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
                buf.extend_from_slice(&entry.flags.to_le_bytes());
                buf.extend_from_slice(&method.to_le_bytes());
                buf.extend_from_slice(&0u16.to_le_bytes()); // time
                buf.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
                buf.extend_from_slice(&crc.to_le_bytes());
                buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                buf.extend_from_slice(&size.to_le_bytes());
                buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
                buf.extend_from_slice(&0u16.to_le_bytes()); // extra length
            };
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            common(&mut out);
            out.extend_from_slice(name);
            out.extend_from_slice(&payload);

            let (made_by, external) = match entry.unix_mode {
                Some(mode) => ((3u16 << 8) | 20, mode << 16),
                None if entry.name.ends_with('/') => (20u16, 0x10u32),
                None => (20u16, 0x20u32),
            };
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&made_by.to_le_bytes());
            common(&mut central);
            central.extend_from_slice(&0u16.to_le_bytes()); // comment length
            central.extend_from_slice(&0u16.to_le_bytes()); // disk
            central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
            central.extend_from_slice(&external.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    pub(crate) fn write_zip(path: &Path, entries: &[Raw]) -> PathBuf {
        fs::write(path, zip_bytes(entries)).unwrap();
        path.to_path_buf()
    }

    /// An invented SDK archive: `SDK/` with the help file, samples, advanced material, readme.
    pub(crate) fn sdk_entries() -> Vec<Raw> {
        let mut deflated = file("SDK/Advanced/Notes.txt", b"invented advanced notes\r\n");
        deflated.deflate = true;
        vec![
            folder("SDK/"),
            file("SDK/sesdk.chm", &fake_chm("invented help")),
            file("SDK/Readme.txt", b"invented readme"),
            folder("SDK/API_Samples/"),
            folder("SDK/API_Samples/Samples/"),
            file("SDK/API_Samples/Samples/cs/Spin/Spin.cs", b"class Spin {}"),
            file("SDK/API_Samples/Samples/vb/Spin/Spin.vb", b"Module Spin\r\nEnd Module"),
            deflated,
        ]
    }

    /// An invented sample-programs archive: three project folders, no single root.
    pub(crate) fn programs_entries() -> Vec<Raw> {
        vec![
            file("Alpha/Alpha.sln", b"invented"),
            file("Alpha/Alpha/Program.cs", b"class P {}"),
            file("Beta/Beta.vbproj", b"invented"),
            file("Beta/Module1.vb", b"Module M\r\nEnd Module"),
            file("Gamma/readme.txt", b"invented"),
            file("Gamma/data.bin", &[0, 1, 2, 3]),
        ]
    }

    /// Every file below `root` as `rel path -> content`, for comparing trees. The install lock
    /// file directly in `root` ([`INSTALL_LOCK`], install machinery, empty) is left out.
    pub(crate) fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    pub(crate) fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let rel = entry
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if dir == root && rel == INSTALL_LOCK {
                    continue;
                }
                if entry.file_type().unwrap().is_dir() {
                    out.push((format!("{rel}/"), Vec::new()));
                    stack.push(entry.path());
                } else {
                    out.push((rel, fs::read(entry.path()).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    pub(crate) fn names(tree: &[(String, Vec<u8>)]) -> Vec<&str> {
        tree.iter().map(|(n, _)| n.as_str()).collect()
    }

    /// Build a sample-programs-shaped archive with one hostile entry added and install it.
    pub(crate) fn hostile(name: &str, extra: Raw) -> (SdkError, PathBuf) {
        let dir = scratch(name);
        let mut entries = programs_entries();
        entries.push(extra);
        let archive = write_zip(&dir.join("h.zip"), &entries);
        let home = dir.join("home");
        fs::create_dir_all(&home).unwrap();
        let err = install_error(&archive, &home);
        assert_eq!(tree(&home), vec![], "{name}: home changed");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "{name}: something written outside");
        (err, archive)
    }

    pub(crate) fn dir_entry(i: usize) -> Raw {
        folder(&format!("Alpha/d{i}/"))
    }

    /// Install one source and return its error.
    pub(crate) fn install_error(source: &Path, home: &Path) -> SdkError {
        let mut report = install_sources(&[source.to_path_buf()], home, InstallOptions::default());
        report.sources.remove(0).error.expect("the source should be refused")
    }
}

use support::{
    dir_entry, fake_chm, file, folder, hostile, install_error, names, names_in, programs_entries,
    put, scratch, sdk_entries, tree, write_zip,
};

// ---------------------------------------------------------------------------------------------
// Recognition
// ---------------------------------------------------------------------------------------------

const EXPECTED: &str = "expected the SDK archive (one top-level `SDK` folder holding `sesdk.chm` \
                        and `API_Samples`), the sample-programs archive (several project \
                        folders), one of them extracted, or the help file `sesdk.chm`";

fn unknown(reason: &str) -> SourceKind {
    SourceKind::Unknown { reason: format!("{reason}; {EXPECTED}") }
}

#[test]
fn recognises_both_archives_by_structure_not_name() {
    let dir = scratch("identify-archives");
    // Names swapped on purpose: recognition must not look at them.
    let sdk = write_zip(&dir.join("programs.zip"), &sdk_entries());
    let programs = write_zip(&dir.join("SDK.zip"), &programs_entries());
    assert_eq!(identify_source(&sdk), SourceKind::SdkArchive);
    assert_eq!(identify_source(&programs), SourceKind::SampleProgramsArchive);
    // A lower-case `sdk` root is the SDK archive too.
    let lower = write_zip(
        &dir.join("lower.zip"),
        &[file("sdk/SESDK.CHM", b"x"), file("sdk/api_samples/a.cs", b"x")],
    );
    assert_eq!(identify_source(&lower), SourceKind::SdkArchive);
}

#[test]
fn recognises_folders_and_the_help_file() {
    let dir = scratch("identify-folders");
    let sdk = dir.join("unpacked").join("SDK");
    put(&sdk, "sesdk.chm", "x");
    put(&sdk, "API_Samples/Samples/cs/A/A.cs", "x");
    assert_eq!(identify_source(&sdk), SourceKind::SdkFolder);
    assert_eq!(identify_source(&dir.join("unpacked")), SourceKind::SdkFolder);

    let programs = dir.join("programs");
    put(&programs, "One/One.sln", "x");
    put(&programs, "Two/src/deep/Two.vcxproj", "x");
    put(&programs, "Three/notes.txt", "x");
    assert_eq!(identify_source(&programs), SourceKind::SampleProgramsFolder);

    let chm = dir.join("anything.bin");
    fs::write(&chm, fake_chm("invented")).unwrap();
    assert_eq!(identify_source(&chm), SourceKind::HelpFile);
}

#[test]
fn refuses_what_it_does_not_know() {
    let dir = scratch("identify-refuse");
    let random = write_zip(&dir.join("random.zip"), &[file("a.txt", b"x"), file("b.txt", b"y")]);
    assert_eq!(
        identify_source(&random),
        unknown("it holds 0 top-level folder(s), not a set of projects")
    );

    let empty = write_zip(&dir.join("empty.zip"), &[]);
    assert_eq!(identify_source(&empty), unknown("the archive is empty"));

    let other_root =
        write_zip(&dir.join("other.zip"), &[folder("Stuff/"), file("Stuff/a.txt", b"x")]);
    assert_eq!(
        identify_source(&other_root),
        unknown("its single top-level folder is `Stuff`, not `SDK`")
    );

    let bare_sdk = write_zip(&dir.join("bare.zip"), &[file("SDK/Readme.txt", b"x")]);
    assert_eq!(
        identify_source(&bare_sdk),
        unknown("its `SDK` folder lacks `sesdk.chm` or `API_Samples`")
    );

    let few_projects = write_zip(
        &dir.join("few.zip"),
        &[
            file("A/A.sln", b"x"),
            file("B/b.txt", b"x"),
            file("C/c.txt", b"x"),
            file("D/d.txt", b"x"),
        ],
    );
    assert_eq!(
        identify_source(&few_projects),
        unknown("only 1 of its 4 top-level folders hold a solution, project or readme file")
    );

    let sdk_and_more = write_zip(
        &dir.join("mixed.zip"),
        &[file("SDK/sesdk.chm", b"x"), file("Other/a.sln", b"x")],
    );
    assert_eq!(
        identify_source(&sdk_and_more),
        unknown("it holds an `SDK` folder next to other top-level entries")
    );

    let text = dir.join("notes.txt");
    fs::write(&text, "plain invented text").unwrap();
    assert_eq!(
        identify_source(&text),
        unknown("it is neither a zip archive nor a compiled help file")
    );

    assert_eq!(
        identify_source(&dir.join("missing.zip")),
        SourceKind::Unknown { reason: "it does not exist or cannot be read".into() }
    );

    let empty_dir = dir.join("empty-dir");
    fs::create_dir_all(&empty_dir).unwrap();
    assert_eq!(
        identify_source(&empty_dir),
        unknown("it holds 0 top-level folder(s), not a set of projects")
    );
}

// ---------------------------------------------------------------------------------------------
// Install
// ---------------------------------------------------------------------------------------------

const SDK_TREE: [&str; 10] = [
    "API_Samples/",
    "API_Samples/Samples/",
    "API_Samples/Samples/cs/",
    "API_Samples/Samples/cs/Spin/",
    "API_Samples/Samples/cs/Spin/Spin.cs",
    "API_Samples/Samples/vb/",
    "API_Samples/Samples/vb/Spin/",
    "API_Samples/Samples/vb/Spin/Spin.vb",
    "Advanced/",
    "Advanced/Notes.txt",
];

fn sdk_tree_with_chm() -> Vec<&'static str> {
    let mut all = SDK_TREE.to_vec();
    all.push("sesdk.chm");
    all
}

fn placed(home: &Path, names: &[&str], replaced: bool) -> Vec<PlacedPart> {
    names.iter().map(|n| PlacedPart { name: (*n).into(), path: home.join(n), replaced }).collect()
}

#[test]
fn installs_the_sdk_archive_into_an_empty_home() {
    let dir = scratch("install-sdk");
    let archive = write_zip(&dir.join("a.zip"), &sdk_entries());
    let home = dir.join("home");
    let report = install_sources(std::slice::from_ref(&archive), &home, InstallOptions::default());
    assert!(report.is_ok(), "{report:?}");
    let source = &report.sources[0];
    assert_eq!(source.kind, SourceKind::SdkArchive);
    assert_eq!(source.placed, placed(&home, &["API_Samples", "Advanced", "sesdk.chm"], false));
    assert_eq!(source.skipped, vec![]);
    // The readme next to the parts is not an SDK part: left out and reported.
    assert_eq!(source.ignored, vec!["Readme.txt"]);
    let got = tree(&home);
    assert_eq!(names(&got), sdk_tree_with_chm());
    let notes = got.iter().find(|(n, _)| n == "Advanced/Notes.txt").unwrap();
    assert_eq!(notes.1, b"invented advanced notes\r\n");
}

#[test]
fn installs_the_programs_archive_the_help_file_and_folders() {
    let dir = scratch("install-others");
    let home = dir.join("home");
    let programs = write_zip(&dir.join("p.zip"), &programs_entries());
    let chm = dir.join("help.chm");
    fs::write(&chm, fake_chm("invented")).unwrap();
    let report = install_sources(&[programs, chm], &home, InstallOptions::default());
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(report.sources[0].placed, placed(&home, &["Sample_Programs"], false));
    assert_eq!(report.sources[1].kind, SourceKind::HelpFile);
    assert_eq!(report.sources[1].placed, placed(&home, &["sesdk.chm"], false));
    assert_eq!(
        names(&tree(&home)),
        vec![
            "Sample_Programs/",
            "Sample_Programs/Alpha/",
            "Sample_Programs/Alpha/Alpha.sln",
            "Sample_Programs/Alpha/Alpha/",
            "Sample_Programs/Alpha/Alpha/Program.cs",
            "Sample_Programs/Beta/",
            "Sample_Programs/Beta/Beta.vbproj",
            "Sample_Programs/Beta/Module1.vb",
            "Sample_Programs/Gamma/",
            "Sample_Programs/Gamma/data.bin",
            "Sample_Programs/Gamma/readme.txt",
            "sesdk.chm",
        ]
    );
    assert_eq!(fs::read(home.join("sesdk.chm")).unwrap(), fake_chm("invented"));

    // The same content as folders, into a second home.
    let unpacked = dir.join("unpacked");
    let _ = install_sources(
        &[write_zip(&dir.join("s.zip"), &sdk_entries())],
        &unpacked.join("SDK"),
        InstallOptions::default(),
    );
    let programs_dir = dir.join("programs-dir");
    put(&programs_dir, "Alpha/Alpha.sln", "x");
    put(&programs_dir, "Beta/Beta.vbproj", "x");
    let home2 = dir.join("home2");
    let report = install_sources(&[unpacked, programs_dir], &home2, InstallOptions::default());
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(report.sources[0].kind, SourceKind::SdkFolder);
    assert_eq!(report.sources[1].kind, SourceKind::SampleProgramsFolder);
    let mut expected = sdk_tree_with_chm();
    expected.extend([
        "Sample_Programs/",
        "Sample_Programs/Alpha/",
        "Sample_Programs/Alpha/Alpha.sln",
        "Sample_Programs/Beta/",
        "Sample_Programs/Beta/Beta.vbproj",
    ]);
    expected.sort_unstable();
    assert_eq!(names(&tree(&home2)), expected);
}

#[test]
fn an_existing_part_is_kept_unless_replace_is_asked() {
    let dir = scratch("install-existing");
    let home = dir.join("home");
    put(&home, "Readme.txt", "the readme Solid Edge put there");
    put(&home, "api_samples/old.txt", "old");
    let archive = write_zip(&dir.join("a.zip"), &sdk_entries());

    let report =
        install_sources(std::slice::from_ref(&archive), &home, InstallOptions { replace: false });
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(report.sources[0].placed, placed(&home, &["Advanced", "sesdk.chm"], false));
    assert_eq!(
        report.sources[0].skipped,
        vec![SkippedPart { name: "API_Samples".into(), existing: home.join("api_samples") }]
    );
    assert_eq!(report.sources[0].ignored, vec!["Readme.txt"]);
    assert_eq!(
        fs::read_to_string(home.join("Readme.txt")).unwrap(),
        "the readme Solid Edge put there"
    );
    assert!(home.join("api_samples").join("old.txt").is_file());

    let report = install_sources(&[archive], &home, InstallOptions { replace: true });
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(
        report.sources[0].placed,
        placed(&home, &["API_Samples", "Advanced", "sesdk.chm"], true)
    );
    assert_eq!(report.sources[0].skipped, vec![]);
    assert_eq!(report.sources[0].ignored, vec!["Readme.txt"]);
    let mut expected = sdk_tree_with_chm();
    expected.push("Readme.txt");
    expected.sort_unstable();
    assert_eq!(names(&tree(&home)), expected);
    // Replacing never reaches the home's own readme: it is not an SDK part.
    assert_eq!(
        fs::read_to_string(home.join("Readme.txt")).unwrap(),
        "the readme Solid Edge put there"
    );
}

/// The entries a home shared with other content holds before an install, named like the
/// extra top-level entries [`with_extras`] adds to a source, with known bytes.
fn seed_shared_home(home: &Path) -> Vec<(String, Vec<u8>)> {
    put(home, "LICENSE.txt", "the home's own licence");
    put(home, "Tools/run.cmd", "the home's own tool");
    put(home, "Readme.txt", "the home's own readme");
    tree(home)
}

/// An SDK source's entries plus a top-level file and a top-level folder that are not SDK parts.
fn with_extras() -> Vec<support::Raw> {
    let mut entries = sdk_entries();
    entries.push(file("SDK/LICENSE.txt", b"the source's licence"));
    entries.push(folder("SDK/Tools/"));
    entries.push(file("SDK/Tools/run.cmd", b"the source's tool"));
    entries
}

/// The home's own entries, byte for byte, out of a whole tree.
fn shared_entries(tree: &[(String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
    let ours = ["LICENSE.txt", "Readme.txt", "Tools/", "Tools/run.cmd"];
    tree.iter().filter(|(n, _)| ours.contains(&n.as_str())).cloned().collect()
}

#[test]
fn entries_that_are_not_sdk_parts_are_left_out_of_a_shared_home() {
    let dir = scratch("install-extras");
    let archive = write_zip(&dir.join("a.zip"), &with_extras());
    // The same content as a folder: unpack the archive by hand-written entries into a folder.
    let folder_source = dir.join("extracted").join("SDK");
    for (name, data) in [
        ("sesdk.chm", fake_chm("invented help")),
        ("Readme.txt", b"invented readme".to_vec()),
        ("API_Samples/Samples/cs/Spin/Spin.cs", b"class Spin {}".to_vec()),
        ("API_Samples/Samples/vb/Spin/Spin.vb", b"Module Spin\r\nEnd Module".to_vec()),
        ("Advanced/Notes.txt", b"invented advanced notes\r\n".to_vec()),
        ("LICENSE.txt", b"the source's licence".to_vec()),
        ("Tools/run.cmd", b"the source's tool".to_vec()),
    ] {
        let path = folder_source.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    assert_eq!(identify_source(&folder_source), SourceKind::SdkFolder);
    for (label, source) in [("archive", archive), ("folder", folder_source)] {
        for replace in [false, true] {
            let home = dir.join(format!("home-{label}-{replace}"));
            let before = seed_shared_home(&home);
            let report =
                install_sources(std::slice::from_ref(&source), &home, InstallOptions { replace });
            assert!(report.is_ok(), "{label} {replace}: {report:?}");
            let source_report = &report.sources[0];
            assert_eq!(
                source_report.placed,
                placed(&home, &["API_Samples", "Advanced", "sesdk.chm"], false),
                "{label} {replace}"
            );
            assert_eq!(source_report.skipped, vec![], "{label} {replace}");
            assert_eq!(
                source_report.ignored,
                vec!["LICENSE.txt", "Readme.txt", "Tools"],
                "{label} {replace}"
            );
            let after = tree(&home);
            // The home's own entries are byte-identical; the SDK parts are there.
            assert_eq!(shared_entries(&after), before, "{label} {replace}");
            let mut expected = sdk_tree_with_chm();
            expected.extend(["LICENSE.txt", "Readme.txt", "Tools/", "Tools/run.cmd"]);
            expected.sort_unstable();
            assert_eq!(names(&after), expected, "{label} {replace}");
            // Nothing else was left behind (no staging folder, no backup).
            let mut top = names_in(&home);
            top.retain(|n| n != INSTALL_LOCK);
            assert_eq!(
                top,
                vec!["API_Samples", "Advanced", "LICENSE.txt", "Readme.txt", "Tools", "sesdk.chm"],
                "{label} {replace}"
            );
        }
    }
}

#[test]
fn a_chm_extract_with_help_pages_is_placed_and_one_without_is_left_out() {
    let dir = scratch("install-chm-extract");
    // A folder source: the SDK parts plus extracted help pages in chm_extract.
    let with_pages = dir.join("with").join("SDK");
    put(&with_pages, "sesdk.chm", "ITSF invented help");
    put(&with_pages, "API_Samples/Samples/cs/Spin/Spin.cs", "class Spin {}");
    put(&with_pages, "chm_extract/FixtureLib~Widget.html", "<html>invented page</html>");
    put(&with_pages, "chm_extract/toc.hhc", "<ul></ul>");
    assert_eq!(identify_source(&with_pages), SourceKind::SdkFolder);
    // The same with a chm_extract holding no help page.
    let without_pages = dir.join("without").join("SDK");
    put(&without_pages, "sesdk.chm", "ITSF invented help");
    put(&without_pages, "API_Samples/Samples/cs/Spin/Spin.cs", "class Spin {}");
    put(&without_pages, "chm_extract/notes.txt", "the source's notes");
    // An archive holding chm_extract with pages.
    let mut entries = sdk_entries();
    entries.push(folder("SDK/chm_extract/"));
    entries.push(file("SDK/chm_extract/FixtureLib~Widget.html", b"<html>invented page</html>"));
    let archive = write_zip(&dir.join("a.zip"), &entries);

    for (label, source) in [("folder", &with_pages), ("archive", &archive)] {
        // Into an empty home: placed, and the home's extracted help is found.
        let home = dir.join(format!("home-{label}"));
        let report =
            install_sources(std::slice::from_ref(source), &home, InstallOptions::default());
        assert!(report.is_ok(), "{label}: {report:?}");
        let names: Vec<&str> = report.sources[0].placed.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"chm_extract"), "{label}: {names:?}");
        assert!(!report.sources[0].ignored.contains(&"chm_extract".to_owned()), "{label}");
        assert_eq!(
            fs::read_to_string(home.join("chm_extract").join("FixtureLib~Widget.html")).unwrap(),
            "<html>invented page</html>"
        );
        assert_eq!(
            SdkHome::inspect(&home).path(SdkPart::ExtractedHelp),
            Some(home.join("chm_extract").as_path())
        );
    }

    // A home that already has a chm_extract: kept without replace, replaced with it.
    let home = dir.join("home-existing");
    put(&home, "chm_extract/Old.html", "<html>old page</html>");
    let report =
        install_sources(std::slice::from_ref(&with_pages), &home, InstallOptions::default());
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(
        report.sources[0].skipped,
        vec![SkippedPart { name: "chm_extract".into(), existing: home.join("chm_extract") }]
    );
    assert_eq!(names_in(&home.join("chm_extract")), vec!["Old.html"]);
    let report =
        install_sources(std::slice::from_ref(&with_pages), &home, InstallOptions { replace: true });
    assert!(report.is_ok(), "{report:?}");
    assert!(
        report.sources[0].placed.contains(&PlacedPart {
            name: "chm_extract".into(),
            path: home.join("chm_extract"),
            replaced: true
        }),
        "{report:?}"
    );
    assert_eq!(names_in(&home.join("chm_extract")), vec!["FixtureLib~Widget.html", "toc.hhc"]);

    // Without help pages it is not a part: left out, the home's own folder untouched.
    for replace in [false, true] {
        let home = dir.join(format!("home-no-pages-{replace}"));
        put(&home, "chm_extract/notes.txt", "the home's notes");
        let report = install_sources(
            std::slice::from_ref(&without_pages),
            &home,
            InstallOptions { replace },
        );
        assert!(report.is_ok(), "{report:?}");
        assert_eq!(report.sources[0].ignored, vec!["chm_extract"]);
        assert_eq!(report.sources[0].placed, placed(&home, &["API_Samples", "sesdk.chm"], false));
        assert_eq!(
            fs::read_to_string(home.join("chm_extract").join("notes.txt")).unwrap(),
            "the home's notes"
        );
        assert_eq!(names_in(&home.join("chm_extract")), vec!["notes.txt"]);
    }
}

#[test]
fn left_out_entries_still_count_towards_the_caps() {
    let dir = scratch("install-extras-caps");
    // A top-level folder that is not a part, holding one file over the entry cap.
    let mut entries = sdk_entries();
    let mut big = file("SDK/Extra/big.bin", b"x");
    big.declared = Some(u32::MAX);
    entries.push(big);
    let archive = write_zip(&dir.join("a.zip"), &entries);
    let home = dir.join("home");
    let err = install_error(&archive, &home);
    assert!(MAX_ENTRY_BYTES < u64::from(u32::MAX));
    assert!(
        matches!(&err, SdkError::EntryTooLarge { entry, .. } if entry == "SDK/Extra/big.bin"),
        "{err:?}"
    );
    assert!(!home.join("API_Samples").exists());
}

#[test]
fn a_source_failing_midway_leaves_the_home_unchanged() {
    let dir = scratch("install-atomic");
    let home = dir.join("home");
    put(&home, "Readme.txt", "kept");
    let before = tree(&home);
    // The last entry produces more bytes than it declares, after the others were unpacked.
    let mut entries = sdk_entries();
    let mut liar = file("SDK/Advanced/zz.txt", b"twenty invented bytes");
    liar.deflate = true;
    liar.declared = Some(4);
    entries.push(liar);
    let archive = write_zip(&dir.join("a.zip"), &entries);
    let err = install_error(&archive, &home);
    assert!(lied(&err, "SDK/Advanced/zz.txt", 4), "{err:?}");
    assert_eq!(tree(&home), before, "home changed");

    // A source refused while unpacking, into a home that did not exist, leaves an empty home
    // holding only the install lock (the home is never removed again: see install_sources).
    let fresh = dir.join("fresh");
    install_error(&archive, &fresh);
    assert_eq!(names_in(&fresh), [INSTALL_LOCK]);
}

#[test]
fn unknown_sources_and_overlaps_are_refused() {
    let dir = scratch("install-refuse");
    let home = dir.join("home");
    let text = dir.join("notes.txt");
    fs::write(&text, "plain").unwrap();
    assert!(matches!(install_error(&text, &home), SdkError::NotRecognised { .. }));

    // A sample-programs folder inside the home cannot be copied into it.
    put(&home, "Sample_Programs/A/A.sln", "x");
    put(&home, "Sample_Programs/B/B.sln", "x");
    let err = install_error(&home.join("Sample_Programs"), &home);
    assert!(matches!(err, SdkError::Overlap { .. }), "{err:?}");
}

// ---------------------------------------------------------------------------------------------
// Hostile archives
// ---------------------------------------------------------------------------------------------

/// Whether `err` reports an entry yielding more than its declared size: either this crate's own
/// check, or the zip reader's (which fires first for deflated data).
fn lied(err: &SdkError, name: &str, size: u64) -> bool {
    match err {
        SdkError::SizeMismatch { entry, declared, .. } => entry == name && *declared == size,
        SdkError::Archive { source, .. } => {
            source.to_string() == "File is larger than its declared uncompressed size"
        }
        _ => false,
    }
}

fn unsafe_reason(err: &SdkError) -> Option<(&str, &UnsafeReason)> {
    match err {
        SdkError::UnsafeEntry { entry, reason, .. } => Some((entry.as_str(), reason)),
        _ => None,
    }
}

#[test]
fn hostile_names_are_refused() {
    let cases: [(&str, &str, UnsafeReason); 9] = [
        ("dotdot", "Alpha/../../evil.txt", UnsafeReason::ParentDir),
        ("absolute", "/evil.txt", UnsafeReason::Absolute),
        ("backslash-absolute", "\\evil.txt", UnsafeReason::Absolute),
        ("drive", "C:/evil.txt", UnsafeReason::DrivePrefix),
        ("drive-relative", "C:evil.txt", UnsafeReason::DrivePrefix),
        ("backslash-dotdot", "Alpha\\..\\..\\evil.txt", UnsafeReason::ParentDir),
        ("stream", "Alpha/a.txt:hidden", UnsafeReason::DrivePrefix),
        ("device", "Alpha/con.txt", UnsafeReason::InvalidName),
        ("trailing-dot", "Alpha/evil.", UnsafeReason::InvalidName),
    ];
    for (case, name, reason) in cases {
        let (err, _) = hostile(&format!("hostile-{case}"), file(name, b"x"));
        assert_eq!(unsafe_reason(&err), Some((name, &reason)), "{case}: {err:?}");
    }
}

#[test]
fn hostile_entries_are_refused() {
    let mut link = file("Alpha/link", b"../../outside");
    link.unix_mode = Some(0o120_777);
    let (err, _) = hostile("hostile-symlink", link);
    assert_eq!(unsafe_reason(&err), Some(("Alpha/link", &UnsafeReason::Link)), "{err:?}");

    let mut encrypted = file("Alpha/secret.txt", b"x");
    encrypted.flags = 1;
    let (err, _) = hostile("hostile-encrypted", encrypted);
    assert_eq!(unsafe_reason(&err), Some(("Alpha/secret.txt", &UnsafeReason::Encrypted)));

    let mut bzip = file("Alpha/b.txt", b"x");
    bzip.method = Some(12);
    let (err, _) = hostile("hostile-bzip2", bzip);
    assert_eq!(
        unsafe_reason(&err),
        Some(("Alpha/b.txt", &UnsafeReason::UnsupportedCompression(12)))
    );

    let (err, _) = hostile("hostile-duplicate", file("Alpha/Alpha.sln", b"again"));
    assert_eq!(unsafe_reason(&err).map(|r| r.1), Some(&UnsafeReason::Duplicate), "{err:?}");

    let (err, _) = hostile("hostile-case", file("ALPHA/alpha.SLN", b"again"));
    assert_eq!(
        unsafe_reason(&err),
        Some(("ALPHA/alpha.SLN", &UnsafeReason::CaseCollision)),
        "{err:?}"
    );
}

#[test]
fn size_caps_hold_even_when_headers_lie() {
    // Declared over the per-entry cap: refused from the central directory, nothing read.
    let mut big = file("Alpha/big.bin", b"small really");
    big.declared = Some(u32::try_from(MAX_ENTRY_BYTES + 1).unwrap());
    let (err, _) = hostile("cap-entry", big);
    assert!(
        matches!(&err, SdkError::EntryTooLarge { entry, size, limit, .. }
            if entry == "Alpha/big.bin" && *size == MAX_ENTRY_BYTES + 1 && *limit == MAX_ENTRY_BYTES),
        "{err:?}"
    );

    // Each entry under the cap, together over the total cap.
    let dir = scratch("cap-total");
    let count = MAX_TOTAL_BYTES / MAX_ENTRY_BYTES + 1;
    let mut entries = programs_entries();
    for i in 0..count {
        let mut entry = file(&format!("Alpha/part{i}.bin"), b"x");
        entry.declared = Some(u32::try_from(MAX_ENTRY_BYTES).unwrap());
        entries.push(entry);
    }
    let archive = write_zip(&dir.join("t.zip"), &entries);
    let err = install_error(&archive, &dir.join("home"));
    assert!(matches!(err, SdkError::TotalTooLarge { limit: MAX_TOTAL_BYTES, .. }), "{err:?}");

    // A header lying low: streaming stops one byte past the declared size.
    let mut liar = file("Alpha/liar.txt", b"many more bytes than declared");
    liar.deflate = true;
    liar.declared = Some(3);
    let (err, _) = hostile("cap-liar", liar);
    assert!(lied(&err, "Alpha/liar.txt", 3), "{err:?}");
}

#[test]
fn too_many_entries_are_refused() {
    let dir = scratch("cap-count");
    let mut entries = programs_entries();
    let extra = MAX_ARCHIVE_ENTRIES + 1 - entries.len();
    entries.extend((0..extra).map(dir_entry));
    let archive = write_zip(&dir.join("n.zip"), &entries);
    let expected_count = MAX_ARCHIVE_ENTRIES + 1;
    let err = install_error(&archive, &dir.join("home"));
    assert!(
        matches!(err, SdkError::TooManyEntries { count, limit: MAX_ARCHIVE_ENTRIES, .. } if count == expected_count),
        "{err:?}"
    );
    assert!(!dir.join("home").exists());
}

#[test]
fn a_source_folder_with_a_link_is_refused() {
    let dir = scratch("folder-link");
    let programs = dir.join("programs");
    put(&programs, "A/A.sln", "x");
    put(&programs, "B/B.sln", "x");
    let target = dir.join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    let linked = std::os::windows::fs::symlink_dir(&target, programs.join("A").join("link"));
    if linked.is_err() {
        // Creating links needs a privilege on Windows without developer mode; nothing to test.
        return;
    }
    let err = install_error(&programs, &dir.join("home"));
    assert_eq!(unsafe_reason(&err), Some(("A/link", &UnsafeReason::Link)), "{err:?}");
}

// ---------------------------------------------------------------------------------------------
// Choosing the home
// ---------------------------------------------------------------------------------------------

#[test]
fn choose_home_with_real_folders() {
    let dir = scratch("choose");
    let fallback = dir.join("fallback");
    let install = dir.join("install");
    fs::create_dir_all(&install).unwrap();
    assert_eq!(
        choose_home(Some(&install), &fallback),
        HomeChoice { path: install.join("SDK"), reason: HomeReason::InstallRootWritable }
    );
    fs::create_dir_all(install.join("SDK")).unwrap();
    assert_eq!(
        choose_home(Some(&install), &fallback),
        HomeChoice { path: install.join("SDK"), reason: HomeReason::InstallSdkWritable }
    );
    // The probe file is gone again.
    assert_eq!(fs::read_dir(install.join("SDK")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&install).unwrap().count(), 1);
    assert_eq!(
        choose_home(None, &fallback),
        HomeChoice { path: fallback.clone(), reason: HomeReason::NoInstallRoot }
    );
    let missing = dir.join("no-install");
    assert_eq!(
        choose_home(Some(&missing), &fallback),
        HomeChoice {
            path: fallback.clone(),
            reason: HomeReason::InstallNotWritable { tested: missing }
        }
    );
}

#[test]
fn choose_home_falls_back_when_not_writable() {
    let dir = scratch("choose-injected");
    let fallback = dir.join("fallback");
    let install = dir.join("install");
    fs::create_dir_all(install.join("SDK")).unwrap();
    let mut asked = Vec::new();
    let choice = choose_home_with(Some(&install), &fallback, |p| {
        asked.push(p.to_path_buf());
        false
    });
    assert_eq!(
        choice,
        HomeChoice {
            path: fallback.clone(),
            reason: HomeReason::InstallNotWritable { tested: install.join("SDK") },
        }
    );
    assert_eq!(asked, vec![install.join("SDK")]);

    let bare = dir.join("bare");
    fs::create_dir_all(&bare).unwrap();
    assert_eq!(
        choose_home_with(Some(&bare), &fallback, |_| false),
        HomeChoice { path: fallback, reason: HomeReason::InstallNotWritable { tested: bare } }
    );
}

/// `InstallReport` is the type callers print; keep its default empty.
#[test]
fn an_empty_install_is_ok() {
    let report: InstallReport =
        install_sources(&[], &scratch("empty-install").join("home"), InstallOptions::default());
    assert!(report.is_ok());
    assert!(report.sources.is_empty());
}

// ---------------------------------------------------------------------------------------------
// End-record preflight, special files, overlap, occupied names, stale staging
// ---------------------------------------------------------------------------------------------

/// A classic end-of-central-directory record with nothing before it.
fn end_record(entries: u16, directory_size: u32) -> Vec<u8> {
    let mut out = 0x0605_4b50u32.to_le_bytes().to_vec();
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&entries.to_le_bytes());
    out.extend_from_slice(&entries.to_le_bytes());
    out.extend_from_slice(&directory_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn an_end_record_over_the_caps_is_refused_before_parsing() {
    let dir = scratch("eocd-caps");
    // 60,000 entries claimed, an empty central directory: the zip reader would fail on the
    // missing headers with an archive error; the preflight refuses it on the count first.
    let count = dir.join("count.zip");
    fs::write(&count, end_record(60_000, 0)).unwrap();
    assert_eq!(
        identify_source(&count),
        SourceKind::Unknown {
            reason: format!("{} refused: 60000 entries, over the cap of 50000", count.display())
        }
    );
    let err = install_error(&count, &dir.join("home"));
    assert!(
        matches!(err, SdkError::TooManyEntries { count: 60_000, limit: MAX_ARCHIVE_ENTRIES, .. }),
        "{err:?}"
    );
    assert!(!dir.join("home").exists());

    // A central directory declared at 80 MiB, over the 64 MiB cap.
    let size = dir.join("size.zip");
    fs::write(&size, end_record(1, 80 * 1024 * 1024)).unwrap();
    let err = install_error(&size, &dir.join("home"));
    assert!(
        matches!(
            err,
            SdkError::CentralDirectoryTooLarge { size: 83_886_080, limit: 67_108_864, .. }
        ),
        "{err:?}"
    );
    assert_eq!(MAX_CENTRAL_DIRECTORY_BYTES, 67_108_864);

    // Zip64: the classic record holds the sentinels and the zip64 record, found through its
    // locator, claims 7 million entries. The first four bytes make it look like an archive.
    let mut bytes = b"PK\x03\x04".to_vec();
    bytes.extend_from_slice(&0x0606_4b50u32.to_le_bytes()); // zip64 record, at offset 4
    bytes.extend_from_slice(&44u64.to_le_bytes()); // size of the rest of the record
    bytes.extend_from_slice(&[45, 0, 45, 0]); // versions
    bytes.extend_from_slice(&[0; 8]); // disk numbers
    bytes.extend_from_slice(&7_000_000u64.to_le_bytes()); // entries on this disk
    bytes.extend_from_slice(&7_000_000u64.to_le_bytes()); // entries
    bytes.extend_from_slice(&0u64.to_le_bytes()); // directory size
    bytes.extend_from_slice(&0u64.to_le_bytes()); // directory offset
    bytes.extend_from_slice(&0x0706_4b50u32.to_le_bytes()); // locator
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&4u64.to_le_bytes()); // where the zip64 record is
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend(end_record(u16::MAX, u32::MAX));
    let zip64 = dir.join("zip64.zip");
    fs::write(&zip64, bytes).unwrap();
    let err = install_error(&zip64, &dir.join("home"));
    assert!(matches!(err, SdkError::TooManyEntries { count: 7_000_000, .. }), "{err:?}");
}

#[test]
fn a_home_inside_a_source_folder_is_refused_before_it_is_created() {
    let dir = scratch("overlap-missing-home");
    let programs = dir.join("programs");
    put(&programs, "A/A.sln", "x");
    put(&programs, "B/B.sln", "x");
    for home in [programs.join("new home"), programs.join("deeper").join("home")] {
        let err = install_error(&programs, &home);
        assert!(matches!(err, SdkError::Overlap { .. }), "{err:?}");
        assert!(!home.exists());
    }
    assert!(!programs.join("deeper").exists());
    assert_eq!(names(&tree(&programs)), vec!["A/", "A/A.sln", "B/", "B/B.sln"]);
}

#[test]
fn a_file_named_sdk_sends_the_home_to_the_fallback() {
    let dir = scratch("choose-occupied");
    let install = dir.join("install");
    put(&install, "SDK", "a file, not a folder");
    let fallback = dir.join("fallback");
    let expected = HomeChoice {
        path: fallback.clone(),
        reason: HomeReason::InstallSdkOccupied { path: install.join("SDK") },
    };
    assert_eq!(choose_home_with(Some(&install), &fallback, |_| true), expected);
    assert_eq!(choose_home(Some(&install), &fallback), expected);
}

#[test]
fn stale_staging_folders_are_removed_and_live_ones_kept() {
    let dir = scratch("stale-staging");
    let home = dir.join("home");
    let two_hours_ago = SystemTime::now().checked_sub(Duration::from_secs(2 * 60 * 60)).unwrap();
    let age = |lock: &Path| {
        File::options().write(true).open(lock).unwrap().set_modified(two_hours_ago).unwrap();
    };
    // Old and unlocked, with the ownership marker: a crashed install. Removed.
    put(&home, ".se-mcp-staging-1-1-1/partial.txt", "x");
    put(&home, ".se-mcp-staging-1-1-1/.se-mcp-staging-owner", "x");
    put(&home, ".se-mcp-staging-1-1-1.lock", "");
    age(&home.join(".se-mcp-staging-1-1-1.lock"));
    // Old but locked: an install still running. Kept.
    put(&home, ".se-mcp-staging-2-2-2/partial.txt", "x");
    put(&home, ".se-mcp-staging-2-2-2/.se-mcp-staging-owner", "x");
    put(&home, ".se-mcp-staging-2-2-2.lock", "");
    age(&home.join(".se-mcp-staging-2-2-2.lock"));
    let held = File::options()
        .read(true)
        .write(true)
        .open(home.join(".se-mcp-staging-2-2-2.lock"))
        .unwrap();
    held.lock().unwrap();
    // Fresh: kept.
    put(&home, ".se-mcp-staging-3-3-3/partial.txt", "x");
    put(&home, ".se-mcp-staging-3-3-3/.se-mcp-staging-owner", "x");
    put(&home, ".se-mcp-staging-3-3-3.lock", "");
    // Old and unlocked but without the ownership marker: not made by this module. Kept.
    put(&home, ".se-mcp-staging-4-4-4/partial.txt", "x");
    put(&home, ".se-mcp-staging-4-4-4.lock", "");
    age(&home.join(".se-mcp-staging-4-4-4.lock"));
    // Not ours: never touched, whatever their age.
    put(&home, ".se-mcp-other/partial.txt", "x");
    put(&home, "Readme.txt", "x");
    age(&home.join("Readme.txt"));

    let report = install_sources(&[], &home, InstallOptions::default());
    assert!(report.is_ok());
    let mut left: Vec<String> = fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(
        left,
        vec![
            ".se-mcp-install.lock",
            ".se-mcp-other",
            ".se-mcp-staging-2-2-2",
            ".se-mcp-staging-2-2-2.lock",
            ".se-mcp-staging-3-3-3",
            ".se-mcp-staging-3-3-3.lock",
            ".se-mcp-staging-4-4-4",
            ".se-mcp-staging-4-4-4.lock",
            "Readme.txt",
        ]
    );
    drop(held);
}

// ---------------------------------------------------------------------------------------------
// Ambiguous end records, reserved names, `..` in the home
// ---------------------------------------------------------------------------------------------

/// A sample-programs archive whose end record carries `comment` (and `trailing` bytes after it).
#[cfg(test)]
fn with_comment(comment: &[u8], trailing: &[u8]) -> Vec<u8> {
    let mut bytes = support::zip_bytes(&programs_entries());
    let len = bytes.len();
    bytes.truncate(len.saturating_sub(2)); // the empty comment's length
    bytes.extend_from_slice(&u16::try_from(comment.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(comment);
    bytes.extend_from_slice(trailing);
    bytes
}

#[test]
fn an_end_record_hidden_in_the_comment_is_refused() {
    let dir = scratch("eocd-ambiguous");
    // The comment is a whole second end record plus one byte: two readings are possible.
    let mut comment = end_record(1, 46);
    comment.push(b'!');
    let path = dir.join("a.zip");
    fs::write(&path, with_comment(&comment, b"")).unwrap();
    let reason = "more than one end-of-central-directory record could be read";
    assert_eq!(
        identify_source(&path),
        SourceKind::Unknown { reason: format!("{} refused: {reason}", path.display()) }
    );
    let err = install_error(&path, &dir.join("home"));
    assert!(matches!(&err, SdkError::ArchiveLayout { reason: r, .. } if r == reason), "{err:?}");
    assert!(!dir.join("home").exists());

    // Bytes after the comment.
    let trailing = dir.join("trailing.zip");
    fs::write(&trailing, with_comment(b"", b"!")).unwrap();
    let err = install_error(&trailing, &dir.join("home"));
    assert!(
        matches!(&err, SdkError::ArchiveLayout { reason, .. }
            if reason == "bytes follow the end-of-central-directory record"),
        "{err:?}"
    );

    // Data in front of the archive: the zip reader finds it at an offset; refused after opening.
    let mut prefixed = b"PK\x03\x04 prepended".to_vec();
    prefixed.extend(support::zip_bytes(&programs_entries()));
    let shifted = dir.join("prefixed.zip");
    fs::write(&shifted, prefixed).unwrap();
    let err = install_error(&shifted, &dir.join("home"));
    assert!(matches!(err, SdkError::ArchiveLayout { .. } | SdkError::Archive { .. }), "{err:?}");
}

#[test]
fn ordinary_comments_still_open() {
    let dir = scratch("eocd-comments");
    // A plain comment.
    let plain = dir.join("plain.zip");
    fs::write(&plain, with_comment(b"made by hand", b"")).unwrap();
    assert_eq!(identify_source(&plain), SourceKind::SampleProgramsArchive);
    let report = install_sources(&[plain], &dir.join("home"), InstallOptions::default());
    assert!(report.is_ok(), "{report:?}");
    // The signature bytes inside a comment, where the bytes after them cannot form a record that
    // ends within the file (their comment length points past the end): not a second reading.
    let mut comment = b"see PK\x05\x06".to_vec();
    comment.extend_from_slice(&[b'x'; 30]);
    let signature = dir.join("signature.zip");
    fs::write(&signature, with_comment(&comment, b"")).unwrap();
    assert_eq!(identify_source(&signature), SourceKind::SampleProgramsArchive);
}

#[test]
fn reserved_names_are_refused_where_they_would_land_in_the_home() {
    let dir = scratch("reserved");
    let mut entries = sdk_entries();
    entries.push(file("SDK/.se-mcp-staging-evil/x.txt", b"x"));
    let archive = write_zip(&dir.join("a.zip"), &entries);
    let err = install_error(&archive, &dir.join("home"));
    assert_eq!(
        unsafe_reason(&err),
        Some(("SDK/.se-mcp-staging-evil/x.txt", &UnsafeReason::ReservedName)),
        "{err:?}"
    );
    assert_eq!(names_in(&dir.join("home")), [INSTALL_LOCK]);

    // The same in an SDK folder, with another reserved name and other letter case.
    let sdk = dir.join("unpacked").join("SDK");
    put(&sdk, "sesdk.chm", "x");
    put(&sdk, "API_Samples/a.cs", "x");
    put(&sdk, ".SE-MCP-Backup-x", "x");
    let err = install_error(&sdk, &dir.join("home"));
    assert_eq!(unsafe_reason(&err), Some((".SE-MCP-Backup-x", &UnsafeReason::ReservedName)));

    // Below a part the name is harmless and kept.
    let mut programs = programs_entries();
    programs.push(file("Alpha/.se-mcp-notes.txt", b"x"));
    let archive = write_zip(&dir.join("p.zip"), &programs);
    let home = dir.join("home2");
    let report = install_sources(&[archive], &home, InstallOptions::default());
    assert!(report.is_ok(), "{report:?}");
    assert!(home.join("Sample_Programs").join("Alpha").join(".se-mcp-notes.txt").is_file());
}

/// `base/new/../alias/destination` with `new` missing and `alias` a link to the source folder:
/// the home would land inside the source. Refused before anything is created.
fn dotdot_through_a_link_is_refused(linked: std::io::Result<()>, dir: &Path, programs: &Path) {
    if linked.is_err() {
        // Creating links needs a privilege on Windows without developer mode; nothing to test.
        return;
    }
    let home = dir.join("new").join("..").join("alias").join("destination");
    let err = install_error(programs, &home);
    assert!(matches!(&err, SdkError::UnsafeDestination { path } if *path == home), "{err:?}");
    assert!(!dir.join("new").exists());
    assert!(!programs.join("destination").exists());
    // An ordinary missing destination still works.
    let report = install_sources(
        &[programs.to_path_buf()],
        &dir.join("fresh").join("home"),
        InstallOptions::default(),
    );
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn dotdot_after_a_missing_folder_is_refused_windows() {
    let dir = scratch("dotdot-link-windows");
    let programs = dir.join("programs");
    put(&programs, "A/A.sln", "x");
    put(&programs, "B/B.sln", "x");
    let linked = std::os::windows::fs::symlink_dir(&programs, dir.join("alias"));
    dotdot_through_a_link_is_refused(linked, &dir, &programs);
}

#[test]
fn overlapping_installs_into_one_home_place_a_part_once() {
    let dir = scratch("overlapping");
    let archive = write_zip(&dir.join("a.zip"), &sdk_entries());
    let home = dir.join("home");
    let start = std::sync::Barrier::new(2);
    let reports: Vec<InstallReport> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    install_sources(
                        std::slice::from_ref(&archive),
                        &home,
                        InstallOptions::default(),
                    )
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    let placed: Vec<usize> = reports.iter().map(|r| r.sources[0].placed.len()).collect();
    let skipped: Vec<usize> = reports.iter().map(|r| r.sources[0].skipped.len()).collect();
    assert!(reports.iter().all(InstallReport::is_ok));
    // One install placed the three parts, the other found them there and skipped them.
    let mut pairs: Vec<(usize, usize)> = placed.into_iter().zip(skipped).collect();
    pairs.sort_unstable();
    assert_eq!(pairs, [(0, 3), (3, 0)]);
    assert!(home.join(INSTALL_LOCK).is_file());
}

#[test]
fn a_source_refused_before_the_lock_stays_refused() {
    let dir = scratch("install-preflight");
    let progs = dir.join("progs");
    put(&progs, "A/A.sln", "x");
    put(&progs, "B/B.sln", "x");
    // The home would lie inside the source: refused, and the home is never created.
    let home = progs.join("inner").join("home");
    let report = install_sources(std::slice::from_ref(&progs), &home, InstallOptions::default());
    assert!(matches!(report.sources[0].error, Some(SdkError::Overlap { .. })), "{report:?}");
    assert!(report.home_error.is_none());
    assert!(!progs.join("inner").exists());
    // With a valid source next to it the home is locked and created, and the refused source
    // still carries its refusal from before the lock.
    let archive = write_zip(&dir.join("a.zip"), &sdk_entries());
    let report = install_sources(&[progs.clone(), archive], &home, InstallOptions::default());
    assert!(matches!(report.sources[0].error, Some(SdkError::Overlap { .. })), "{report:?}");
    assert!(report.sources[0].placed.is_empty());
    assert_eq!(report.sources[1].placed.len(), 3);
    assert!(!home.join("Sample_Programs").exists());
}

#[test]
fn an_install_that_places_nothing_never_breaks_a_concurrent_one() {
    let dir = scratch("install-race-empty-home");
    let good = write_zip(&dir.join("good.zip"), &sdk_entries());
    let mut entries = sdk_entries();
    entries.push(file("SDK/.se-mcp-staging-evil/x.txt", b"x"));
    let bad = write_zip(&dir.join("bad.zip"), &entries);
    for round in 0..20 {
        let home = dir.join(format!("home-{round}"));
        let start = std::sync::Barrier::new(2);
        let (failed, placed) = std::thread::scope(|scope| {
            let failing = scope.spawn(|| {
                start.wait();
                install_sources(std::slice::from_ref(&bad), &home, InstallOptions::default())
            });
            let placing = scope.spawn(|| {
                start.wait();
                install_sources(std::slice::from_ref(&good), &home, InstallOptions::default())
            });
            (failing.join().unwrap(), placing.join().unwrap())
        });
        assert!(!failed.is_ok());
        assert!(placed.is_ok(), "round {round}: {placed:?}");
        assert_eq!(placed.sources[0].placed.len(), 3, "round {round}");
    }
}

#[test]
fn a_home_that_cannot_be_locked_fails_the_report() {
    let dir = scratch("install-lock-fails");
    let home = dir.join("home");
    // A folder where the lock file belongs: the lock cannot be opened.
    fs::create_dir_all(home.join(INSTALL_LOCK)).unwrap();
    let report = install_sources(&[], &home, InstallOptions::default());
    assert!(report.sources.is_empty());
    assert!(matches!(report.home_error, Some(SdkError::HomeLock { .. })), "{report:?}");
    assert!(!report.is_ok());
    // The cause is the original operating-system error, not a re-made copy: opening a folder
    // as a file is "access denied" (Windows error 5).
    let cause = std::error::Error::source(report.home_error.as_ref().unwrap())
        .and_then(|e| e.downcast_ref::<std::io::Error>())
        .unwrap();
    assert_eq!(cause.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(cause.raw_os_error(), Some(5));
    let archive = write_zip(&dir.join("a.zip"), &sdk_entries());
    let report = install_sources(&[archive], &home, InstallOptions::default());
    assert!(matches!(report.home_error, Some(SdkError::HomeLock { .. })), "{report:?}");
    let lock = home.join(INSTALL_LOCK);
    assert!(
        matches!(&report.sources[0].error, Some(SdkError::HomeUnavailable { path }) if *path == lock)
    );
    assert_eq!(
        report.sources[0].error.as_ref().unwrap().to_string(),
        format!("not installed: the SDK home could not be locked with {}", lock.display())
    );
    assert!(!report.is_ok());
}
