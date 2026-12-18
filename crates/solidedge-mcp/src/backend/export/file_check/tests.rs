// SPDX-License-Identifier: MIT OR Apache-2.0
//! The file check of `se_export` on files written into a scratch folder of each test: one
//! row per format and start, and the cases that are not a readable file. Contents are
//! invented and only as long as the check needs.

use std::fs;

use super::{
    FileCheck, FileFacts, HEADER_BYTES, NATIVE_SIGNATURE, Signature, StartRule, check_file,
};
use crate::backend::export::ExportFormat;
use crate::scratch::Scratch;

/// A native compound-file start followed by some bytes, as Solid Edge writes for a pair it
/// does not translate.
fn native() -> Vec<u8> {
    let mut bytes = NATIVE_SIGNATURE.to_vec();
    bytes.extend_from_slice(&[0; 24]);
    bytes
}

#[test]
fn every_format_is_judged_by_its_own_start() {
    use ExportFormat as F;
    use Signature::{Found, Missing, NoneKnown};
    let rows: [(F, &[u8], Signature); 16] = [
        (F::Step, b"ISO-10303-21;\nHEADER;\n", Found),
        (F::Step, b"%PDF-1.7\n", Missing),
        (F::Parasolid, b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ\n", Found),
        (F::Parasolid, b"ISO-10303-21;\n", Missing),
        (F::Pdf, b"%PDF-1.7\n%\xE2\xE3\n", Found),
        (F::Pdf, b"PDF-1.7\n", Missing),
        (F::Jt, b"Version 10.0 JT\n", Found),
        (F::Jt, b"version 10.0\n", Missing),
        (F::Dwg, b"AC1032\0\0\0", Found),
        (F::Dwg, b"AC2018", Missing),
        (F::Dxf, b"  0\r\nSECTION\r\n  2\r\nHEADER\r\n", Found),
        (F::Dxf, b"0\nSECTION\n", Found),
        (F::Dxf, b"  0\r\nENDSEC\r\n", Missing),
        (F::Dxf, b"999\r\ncomment\r\n", Missing),
        (F::Iges, b"                                                S      1\n", NoneKnown),
        (F::Stl, b"solid part\n", NoneKnown),
    ];
    let scratch = Scratch::new("export-file-check-formats");
    for (n, (format, content, expected)) in rows.into_iter().enumerate() {
        let path = scratch.path().join(format!("copy-{n}.out"));
        fs::write(&path, content).unwrap();
        let bytes = u64::try_from(content.len()).unwrap();
        let facts = FileFacts { bytes, native: false, signature: expected };
        assert_eq!(check_file(&path, format), FileCheck::Read(facts), "row {n}: {format:?}");
        assert_eq!(check_file(&path, format).passed(), expected != Missing, "row {n}");
    }
}

#[test]
fn a_native_copy_under_a_foreign_name_fails_for_every_format() {
    let scratch = Scratch::new("export-file-check-native");
    let path = scratch.path().join("copy.stl");
    fs::write(&path, native()).unwrap();
    for format in [ExportFormat::Stl, ExportFormat::Iges, ExportFormat::Step, ExportFormat::Dxf] {
        let FileCheck::Read(facts) = check_file(&path, format) else { panic!("{format:?}") };
        assert!(facts.native, "{format:?}");
        assert!(!check_file(&path, format).passed(), "{format:?}");
    }
}

#[test]
fn a_missing_an_empty_and_a_folder_target_fail() {
    let scratch = Scratch::new("export-file-check-odd");
    let missing = scratch.path().join("missing.stp");
    assert_eq!(check_file(&missing, ExportFormat::Step), FileCheck::Missing);
    let empty = scratch.path().join("empty.stl");
    fs::write(&empty, b"").unwrap();
    let check = check_file(&empty, ExportFormat::Stl);
    let facts = FileFacts { bytes: 0, native: false, signature: Signature::NoneKnown };
    assert_eq!(check, FileCheck::Read(facts));
    assert!(!check.passed());
    let folder = scratch.path().join("folder.pdf");
    fs::create_dir(&folder).unwrap();
    let check = check_file(&folder, ExportFormat::Pdf);
    assert_eq!(check, FileCheck::Unreadable("it is not a file".to_owned()));
    assert!(!check.passed());
}

#[test]
fn only_the_first_bytes_are_read_and_the_size_is_the_whole_file() {
    let scratch = Scratch::new("export-file-check-long");
    let path = scratch.path().join("long.stp");
    let mut content = b"ISO-10303-21;\n".to_vec();
    content.resize(10_000, b'x');
    fs::write(&path, &content).unwrap();
    let facts = FileFacts { bytes: 10_000, native: false, signature: Signature::Found };
    assert_eq!(check_file(&path, ExportFormat::Step), FileCheck::Read(facts));
    // A signature that begins after the first bytes read is not seen.
    let late = scratch.path().join("late.pdf");
    let mut content = vec![b' '; usize::try_from(HEADER_BYTES).unwrap()];
    content.extend_from_slice(b"%PDF-1.7\n");
    fs::write(&late, &content).unwrap();
    let FileCheck::Read(facts) = check_file(&late, ExportFormat::Pdf) else { panic!("read") };
    assert_eq!(facts.signature, Signature::Missing);
}

#[test]
fn the_signature_words_name_each_measured_start() {
    let words = |f| StartRule::of(f).words();
    assert_eq!(words(ExportFormat::Step).as_deref(), Some("ISO-10303-21"));
    assert_eq!(words(ExportFormat::Jt).as_deref(), Some("Version "));
    assert_eq!(words(ExportFormat::Dxf).as_deref(), Some("0 and SECTION on the next line"));
    assert_eq!(words(ExportFormat::Iges), None);
    assert_eq!(words(ExportFormat::Stl), None);
}
