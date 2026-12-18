// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_export`'s table of formats by kind, its path check on files made at test time in a
//! scratch folder of each test, and the checks after the export. Names are invented.

use std::fs;

use super::*;
use crate::backend::lifecycle::{DocumentRefusal, still_free_for_export};
use crate::backend::links::paths::plain;
use crate::scratch::Scratch;

/// A fresh folder of one test and its path as text; the guard removes the folder when dropped.
fn folder(name: &str) -> (Scratch, String) {
    let scratch = Scratch::new(&format!("export-test-{name}"));
    let text = scratch.path().to_str().unwrap().to_owned();
    (scratch, text)
}

#[test]
fn each_kind_takes_exactly_its_measured_extensions() {
    let model = ["stp", "step", "x_t", "igs", "stl", "jt", "pdf", "dxf"];
    let assembly = ["stp", "step", "x_t", "igs", "stl", "jt", "pdf"];
    let rows: [(DocumentKind, Option<&[&str]>); 10] = [
        (DocumentKind::Part, Some(&model)),
        (DocumentKind::SynchronousPart, Some(&model)),
        (DocumentKind::SheetMetal, Some(&model)),
        (DocumentKind::SynchronousSheetMetal, Some(&model)),
        (DocumentKind::Assembly, Some(&assembly)),
        (DocumentKind::SynchronousAssembly, Some(&assembly)),
        (DocumentKind::Draft, Some(&["pdf", "dxf", "dwg"])),
        (DocumentKind::Weldment, None),
        (DocumentKind::WeldmentAssembly, None),
        (DocumentKind::PartViewer, None),
    ];
    for (kind, expected) in rows {
        assert_eq!(export_extensions(kind), expected, "{kind:?}");
    }
}

#[test]
fn every_extension_has_its_format_without_regard_to_case() {
    let rows = [
        ("stp", ExportFormat::Step),
        ("STEP", ExportFormat::Step),
        ("X_T", ExportFormat::Parasolid),
        ("igs", ExportFormat::Iges),
        ("Stl", ExportFormat::Stl),
        ("jt", ExportFormat::Jt),
        ("pdf", ExportFormat::Pdf),
        ("dxf", ExportFormat::Dxf),
        ("dwg", ExportFormat::Dwg),
    ];
    for (extension, format) in rows {
        assert_eq!(ExportFormat::from_extension(extension), Some(format), "{extension}");
    }
    for other in ["png", "jpg", "x_b", "iges", "par", ""] {
        assert_eq!(ExportFormat::from_extension(other), None, "{other}");
    }
    assert!(ExportFormat::Iges.slow_note().is_some_and(|n| n.contains("about 7 s")));
    assert_eq!(ExportFormat::Step.slow_note(), None);
}

#[test]
fn a_new_file_with_an_extension_of_the_kinds_row_is_taken() {
    let (_scratch, dir) = folder("ok");
    let canonical = plain(&fs::canonicalize(&dir).unwrap()).unwrap();
    let rows = [
        ("Block.STP", DocumentKind::Part, ExportFormat::Step),
        ("block.x_t", DocumentKind::SheetMetal, ExportFormat::Parasolid),
        ("frame.jt", DocumentKind::Assembly, ExportFormat::Jt),
        ("sheet.dwg", DocumentKind::Draft, ExportFormat::Dwg),
    ];
    for (name, kind, format) in rows {
        let (path, found) = check_export_path(&format!(" {dir}\\{name} "), kind).unwrap();
        let expected = format!("{canonical}\\{name}");
        assert!(crate::live::same_file_name(&path, &expected), "{path}");
        assert_eq!(found, format, "{name}");
        assert_eq!(still_free_for_export(&path), Ok(()));
    }
}

#[test]
fn a_pair_outside_the_table_is_refused_with_what_the_kind_takes() {
    let (_scratch, dir) = folder("pairs");
    let cases = [
        (
            "block.dwg",
            DocumentKind::Part,
            "This part document is exported only to .stp, .step, .x_t, .igs, .stl, .jt, .pdf or \
             .dxf; Solid Edge writes other formats as a copy in its own format under the foreign \
             name, or shows a dialog.",
        ),
        (
            "frame.dxf",
            DocumentKind::Assembly,
            "This assembly document is exported only to .stp, .step, .x_t, .igs, .stl, .jt or \
             .pdf; Solid Edge writes other formats as a copy in its own format under the foreign \
             name, or shows a dialog.",
        ),
        (
            "sheet.stp",
            DocumentKind::Draft,
            "This draft document is exported only to .pdf, .dxf or .dwg; Solid Edge writes other \
             formats as a copy in its own format under the foreign name, or shows a dialog.",
        ),
        (
            "block.png",
            DocumentKind::SheetMetal,
            "This sheet metal document is exported only to .stp, .step, .x_t, .igs, .stl, .jt, \
             .pdf or .dxf; Solid Edge writes other formats as a copy in its own format under the \
             foreign name, or shows a dialog. For a picture, use se_view.",
        ),
        (
            "frame.stp",
            DocumentKind::Weldment,
            "This weldment document is not exported: its formats were not measured. se_export \
             takes part, sheet metal, assembly and draft documents.",
        ),
    ];
    for (name, kind, expected) in cases {
        let e = check_export_path(&format!("{dir}\\{name}"), kind).unwrap_err();
        assert_eq!(e, expected, "{name}");
    }
}

#[test]
fn a_path_that_exists_or_has_a_bad_shape_is_refused() {
    let (_scratch, dir) = folder("refused");
    fs::write(format!("{dir}\\old.stp"), b"kept").unwrap();
    let part = DocumentKind::Part;
    let cases = [
        (format!("{dir}\\old.stp"), "The file exists already"),
        (format!("{dir}\\missing\\new.stp"), "`path`'s folder does not exist"),
        ("new.stp".to_owned(), "absolute path on a drive, like C:\\Work\\bracket.stp"),
        (r"\\server\share\new.stp".to_owned(), "absolute path on a drive"),
        (format!("{dir}\\aux.stp"), "reserved device name"),
        (format!("{dir}\\.stp"), "exported only to"),
        (format!("{dir}\\{}.stp", "x".repeat(MAX_DOCUMENT_PATH_BYTES)), "longer than 1024"),
    ];
    for (path, expected) in cases {
        let e = check_export_path(&path, part).unwrap_err();
        assert!(e.contains(expected), "{path}: {e}");
    }
    assert_eq!(fs::read(format!("{dir}\\old.stp")).unwrap(), b"kept");
    let taken = still_free_for_export(&format!("{dir}\\old.stp")).unwrap_err();
    assert!(matches!(&taken, DocumentRefusal::ExportTargetTaken(_)), "{taken:?}");
    assert!(taken.to_string().starts_with("Nothing was exported. The file exists already"));
}

/// A document state with both fields answered.
fn state(full: &str, dirty: bool) -> DocState {
    DocState { full_path: Some(full.to_owned()), dirty: Some(dirty) }
}

/// An export whose file passed, with the document's state `after`.
fn exported(after: DocState) -> Exported {
    let facts = FileFacts { bytes: 512, native: false, signature: Signature::Found };
    Exported {
        document: DocId(1),
        format: ExportFormat::Step,
        path: r"C:\Work\block.stp".to_owned(),
        before: DocState { full_path: Some(String::new()), dirty: Some(true) },
        after,
        file: FileCheck::Read(facts),
    }
}

#[test]
fn an_export_is_verified_only_with_the_file_and_the_document_unchanged() {
    assert!(exported(state("", true)).verified());
    assert!(!exported(state(r"C:\Work\block.stp", true)).verified(), "renamed");
    assert!(!exported(state("", false)).verified(), "Dirty changed");
    let mut unknown = exported(DocState { full_path: None, dirty: Some(true) });
    unknown.before.full_path = None;
    assert!(!unknown.document_unchanged(), "an unanswered FullName is not a pass");
    let mut native = exported(state("", true));
    let facts = FileFacts { bytes: 512, native: true, signature: Signature::NoneKnown };
    native.file = FileCheck::Read(facts);
    assert!(!native.verified());
}
