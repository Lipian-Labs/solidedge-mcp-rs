// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared test helpers: lay the synthetic fixtures of `se-index` out the way real sources are
//! laid out (an IDL folder; an SDK folder with `chm_extract` and `API_Samples/Samples`) in a
//! scratch folder, build an index from them through the same code path as
//! `index build --idl ... --sdk ...`, and make invented SDK downloads (zip archives written by
//! hand), sample programs and a stand-in help decompiler at test time.
#![cfg(test)]
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use se_index::sdk::{SdkError, decompile_help_with};
use solidedge_mcp::index_build::{self, BuildPlan, BuildSummary, SdkPlan, SignatureSource};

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
    let sdk = if with_help { SdkPlan::at(&sources.sdk, None) } else { SdkPlan::none() };
    let plan = BuildPlan {
        index: index.clone(),
        signatures: SignatureSource::Idl { dir: sources.idl },
        sdk,
    };
    let summary = index_build::build(&plan, &mut |_| {}).unwrap();
    (index, summary)
}

/// Write `text` to `root/rel`, creating folders.
pub fn put(root: &Path, rel: &str, text: &[u8]) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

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

/// A minimal compiled help file whose directory lists `names`, one 4096-byte listing chunk.
/// Nothing else is in it: only the directory is ever read (the decompiler is a stand-in).
#[allow(clippy::arithmetic_side_effects)]
pub fn chm_listing(names: &[String]) -> Vec<u8> {
    const CHUNK: usize = 4096;
    let mut entries = Vec::new();
    for name in names {
        entries.extend(encint(name.len() as u64));
        entries.extend_from_slice(name.as_bytes());
        entries.extend([0u8, 0, 0]);
    }
    assert!(20 + entries.len() <= CHUNK, "too many names for one chunk");
    let mut chunk = b"PMGL".to_vec();
    chunk.extend_from_slice(&((CHUNK - 20 - entries.len()) as u32).to_le_bytes());
    chunk.extend_from_slice(&0u32.to_le_bytes());
    chunk.extend_from_slice(&(-1i32).to_le_bytes());
    chunk.extend_from_slice(&(-1i32).to_le_bytes());
    chunk.extend(entries);
    chunk.resize(CHUNK, 0);
    let mut itsp = b"ITSP".to_vec();
    itsp.extend_from_slice(&1u32.to_le_bytes());
    itsp.extend_from_slice(&84u32.to_le_bytes());
    itsp.resize(16, 0);
    itsp.extend_from_slice(&(CHUNK as u32).to_le_bytes());
    itsp.resize(44, 0);
    itsp.extend_from_slice(&1u32.to_le_bytes());
    itsp.resize(84, 0);
    itsp.extend(chunk);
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

/// A help file stand-in whose directory lists the fixture help pages and contents file, which
/// [`fixture_decompiler`] writes.
pub fn fake_chm() -> Vec<u8> {
    let mut names: Vec<String> = fs::read_dir(fixtures().join("help"))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_type().unwrap().is_file())
        .map(|e| format!("/{}", e.file_name().to_string_lossy()))
        .collect();
    names.sort();
    names.insert(0, "/".to_owned());
    chm_listing(&names)
}

/// Invented sample programs: three projects in C#, classic Visual Basic and C++.
pub const PROGRAM_FILES: [(&str, &str); 6] = [
    ("Alpha/Alpha.sln", "invented solution"),
    (
        "Alpha/Alpha/Program.cs",
        "// Spins a widget.\nclass Alpha { void Run() { widget.Spin(2.0); } }\n",
    ),
    ("Beta/Beta.vbp", "invented project"),
    ("Beta/Module1.bas", "Attribute VB_Name = \"Module1\"\nSub Fold()\nEnd Sub\n"),
    ("Gamma/Gamma.vcxproj", "invented project"),
    ("Gamma/main.cpp", "// Turns a gizmo.\nint main() { return 0; }\n"),
];

/// Lay the invented sample programs out in `dir`.
pub fn programs_folder(dir: &Path) {
    for (rel, text) in PROGRAM_FILES {
        put(dir, rel, text.as_bytes());
    }
}

/// An SDK home in `home`: the help file stand-in, `API_Samples/Samples` from the fixtures,
/// `Advanced`, and the sample programs, each when asked for.
pub fn sdk_home(home: &Path, help: bool, api: bool, advanced: bool, programs: bool) {
    fs::create_dir_all(home).unwrap();
    if help {
        fs::write(home.join("sesdk.chm"), fake_chm()).unwrap();
    }
    if api {
        copy_tree(
            &fixtures().join("help").join("samples"),
            &home.join("API_Samples").join("Samples"),
        );
    }
    if advanced {
        put(home, "Advanced/Notes.txt", b"invented notes");
    }
    if programs {
        programs_folder(&home.join("Sample_Programs"));
    }
}

/// A decompiler that fills the output with the fixture help pages and contents file, through
/// the real cache logic of `decompile_help_with`.
pub fn fixture_decompiler(chm: &Path, cache: &Path) -> Result<PathBuf, SdkError> {
    decompile_help_with(chm, cache, |_, out| {
        fixture_help_into(out);
        Ok(())
    })
}

/// Copy the fixture help pages and contents file into `out`, as a decompile would.
pub fn fixture_help_into(out: &Path) {
    for entry in fs::read_dir(fixtures().join("help")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), out.join(entry.file_name())).unwrap();
        }
    }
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

/// A zip archive of stored entries, headers written by hand (a name ending in `/` is a folder).
pub fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let common = |buf: &mut Vec<u8>| {
            buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
            buf.extend_from_slice(&0u16.to_le_bytes()); // flags
            buf.extend_from_slice(&0u16.to_le_bytes()); // stored
            buf.extend_from_slice(&0u16.to_le_bytes()); // time
            buf.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes()); // extra length
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        let external: u32 = if name.ends_with('/') { 0x10 } else { 0x20 };
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // made by
        common(&mut central);
        central.extend_from_slice(&0u16.to_le_bytes()); // comment length
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        central.extend_from_slice(&external.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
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

/// An invented SDK download at `path`: one `SDK` folder with the help file stand-in, a C#
/// sample, advanced notes and a readme.
pub fn sdk_archive(path: &Path) -> PathBuf {
    let chm = fake_chm();
    let entries: Vec<(&str, &[u8])> = vec![
        ("SDK/", b""),
        ("SDK/sesdk.chm", &chm),
        ("SDK/Readme.txt", b"invented readme"),
        ("SDK/API_Samples/", b""),
        ("SDK/API_Samples/Samples/", b""),
        ("SDK/API_Samples/Samples/cs/Spin/Spin.cs", b"class Spin {}"),
        ("SDK/Advanced/Notes.txt", b"invented notes"),
    ];
    fs::write(path, zip_bytes(&entries)).unwrap();
    path.to_path_buf()
}

/// An invented sample-programs download at `path`: the three projects of [`PROGRAM_FILES`].
pub fn programs_archive(path: &Path) -> PathBuf {
    let entries: Vec<(&str, &[u8])> =
        PROGRAM_FILES.iter().map(|(rel, text)| (*rel, text.as_bytes())).collect();
    fs::write(path, zip_bytes(&entries)).unwrap();
    path.to_path_buf()
}
