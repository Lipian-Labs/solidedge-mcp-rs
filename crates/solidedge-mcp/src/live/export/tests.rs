// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_export`'s argument checks and text, written out by hand. Names and paths are invented;
//! the paths the checks look at are in a scratch folder of each test.

use super::*;
use crate::backend::export::DocState;
use crate::backend::lifecycle::DocumentRefusal;
use crate::backend::modeling::DocId;
use crate::scratch::Scratch;

/// doc-1, a part se_part_new created, and doc-2, a draft se_open opened.
fn reg() -> Registered {
    Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: vec![(DocId(2), DocumentKind::Draft)],
        sketches: Vec::new(),
    }
}

fn args(document: &str, path: &str) -> ExportArgs {
    ExportArgs { document: document.to_owned(), path: path.to_owned(), dry_run: None }
}

/// A STEP export of doc-1 to `C:\Work\block.stp` whose file holds `file`, the document
/// unchanged.
fn exported(format: ExportFormat, file: FileCheck) -> Exported {
    let state = DocState { full_path: Some(String::new()), dirty: Some(true) };
    Exported {
        document: DocId(1),
        format,
        path: r"C:\Work\block.stp".to_owned(),
        before: state.clone(),
        after: state,
        file,
    }
}

/// A file read with `bytes`, `native` and `signature`.
fn read(bytes: u64, native: bool, signature: Signature) -> FileCheck {
    FileCheck::Read(FileFacts { bytes, native, signature })
}

#[test]
fn the_kind_recorded_for_the_id_decides_the_extensions() {
    let scratch = Scratch::new("live-export-kinds");
    let dir = scratch.path().to_str().unwrap().to_owned();
    let sheet = format!("{dir}\\sheet.dwg");
    let spec = prepare_export(&args("doc-2", &sheet), &reg()).unwrap();
    assert_eq!((spec.document, spec.format), (DocId(2), ExportFormat::Dwg));
    assert_eq!(
        prepare_export(&args("doc-1", &sheet), &reg()).unwrap_err(),
        format!(
            "This part document is exported only to .stp, .step, .x_t, .igs, .stl, .jt, .pdf or \
             .dxf; Solid Edge writes other formats as a copy in its own format under the foreign \
             name, or shows a dialog. (`path` was \"{sheet}\"; nothing was sent.)"
        )
    );
    let unknown = prepare_export(&args("doc-5", &sheet), &reg()).unwrap_err();
    assert!(unknown.starts_with("No document doc-5 is registered"), "{unknown}");
}

#[test]
fn a_dry_run_names_the_format_and_the_iges_time() {
    let step = ExportSpec {
        document: DocId(1),
        path: r"C:\Work\block.stp".to_owned(),
        format: ExportFormat::Step,
    };
    assert_eq!(
        export_dry_run(&step),
        "Dry run: doc-1 would be exported as STEP to the new file \"C:\\Work\\block.stp\".\n\
         Nothing was sent to Solid Edge and nothing changed.\n"
    );
    let iges = ExportSpec { format: ExportFormat::Iges, ..step };
    assert!(export_dry_run(&iges).contains("IGES takes about 7 s"));
}

#[test]
fn a_passed_export_lists_every_check() {
    let done = exported(ExportFormat::Step, read(2048, false, Signature::Found));
    assert_eq!(
        export_answer(Ok(done)).unwrap(),
        "Exported doc-1 as STEP to \"C:\\Work\\block.stp\". The open document keeps its name; \
         the file is a copy.\nChecks after exporting:\n- file: 2048 bytes on disk\n- format \
         signature: found (ISO-10303-21)\n- native copy: no\n- document full path: unchanged \
         (never saved)\n- unsaved changes flag: unchanged (Dirty is true)\n"
    );
}

#[test]
fn a_native_copy_is_an_error_that_leaves_the_file() {
    let done = exported(ExportFormat::Iges, read(9000, true, Signature::NoneKnown));
    let text = export_answer(Ok(done)).unwrap_err();
    let expected = [
        "- format signature: none is fixed for IGES; not checked\n",
        "- native copy: YES; the file starts as a Solid Edge document does, so Solid Edge wrote \
         a copy in its own format under the IGES name\n",
        "IGES takes about 7 s in Solid Edge",
        "Not every check passed. The file \"C:\\Work\\block.stp\" was left on disk (this server \
         never deletes files); look at it and at se_documents before relying on either.\n",
    ];
    for line in expected {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

#[test]
fn a_missing_file_a_wrong_start_and_a_changed_document_fail() {
    let missing = export_answer(Ok(exported(ExportFormat::Pdf, FileCheck::Missing)));
    let missing = missing.unwrap_err();
    assert!(missing.contains("- file: NOT FOUND on disk\n"), "{missing}");
    assert!(missing.ends_with("no file was written; look at se_documents.\n"), "{missing}");
    let wrong = exported(ExportFormat::Pdf, read(10, false, Signature::Missing));
    let wrong = export_answer(Ok(wrong)).unwrap_err();
    assert!(wrong.contains("- format signature: MISSING (a PDF file starts with %PDF-)"));
    let mut saved = exported(ExportFormat::Step, read(10, false, Signature::Found));
    saved.after = DocState { full_path: Some(r"C:\Work\block.stp".to_owned()), dirty: Some(false) };
    let saved = export_answer(Ok(saved)).unwrap_err();
    assert!(saved.contains("CHANGED from never saved to \"C:\\Work\\block.stp\""), "{saved}");
    assert!(saved.contains("CHANGED (Dirty was true, now false)"), "{saved}");
}

#[test]
fn a_refusal_is_its_sentence() {
    let refusal = DocumentRefusal::ExportTargetTaken("The file exists already.".to_owned());
    assert_eq!(
        export_answer(Err(refusal)).unwrap_err(),
        "Nothing was exported. The file exists already."
    );
}
