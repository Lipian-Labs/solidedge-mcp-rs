// SPDX-License-Identifier: MIT OR Apache-2.0
//! The document tools' argument checks and text, written out by hand. Names and paths are
//! invented; the paths the checks look at are in a scratch folder of each test.

use std::fs;

use super::*;
use crate::backend::lifecycle::DocumentRefusal;
use crate::scratch::Scratch;

fn reg() -> Registered {
    Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: vec![(DocId(2), DocumentKind::Assembly)],
        sketches: Vec::new(),
    }
}

fn save_args(document: &str, save_as: Option<&str>) -> SaveArgs {
    SaveArgs { document: document.to_owned(), save_as: save_as.map(str::to_owned), dry_run: None }
}

#[test]
fn ids_must_be_registered_but_may_be_of_any_kind() {
    let close = |document: &str| {
        prepare_close(&CloseArgs { document: document.to_owned(), discard: None }, &reg())
    };
    assert_eq!(close("doc-2"), Ok(CloseSpec { document: DocId(2), discard: false }));
    assert_eq!(
        close("doc-7").unwrap_err(),
        "No document doc-7 is registered in this session (known: doc-1, doc-2). se_save, \
         se_close and se_export work only on documents se_part_new created or se_open opened."
    );
    assert_eq!(
        close("Part1").unwrap_err(),
        "`document` is \"Part1\"; give an id se_part_new or se_open returned, like doc-1."
    );
    let discard = CloseArgs { document: "doc-1".to_owned(), discard: Some(true) };
    assert!(prepare_close(&discard, &reg()).unwrap().discard);
    assert_eq!(prepare_save(&save_args("doc-1", Some("  ")), &reg()).unwrap().target, None);
}

#[test]
fn save_as_takes_the_extension_of_the_documents_kind_and_quotes_a_refused_path() {
    let scratch = Scratch::new("live-lifecycle-save-as");
    let dir = scratch.path().to_str().unwrap().to_owned();
    let assembly = format!("{dir}\\copy.asm");
    let spec = prepare_save(&save_args("doc-2", Some(&assembly)), &reg()).unwrap();
    assert!(spec.target.is_some_and(|t| t.ends_with("copy.asm")));
    let part = format!("{dir}\\copy.par");
    assert_eq!(
        prepare_save(&save_args("doc-2", Some(&part)), &reg()).unwrap_err(),
        format!(
            "`as` must end in .asm for this assembly document. (`as` was \"{part}\"; nothing \
             was sent.)"
        )
    );
    fs::write(&part, b"kept").unwrap();
    let e = prepare_save(&save_args("doc-1", Some(&part)), &reg()).unwrap_err();
    assert!(e.starts_with("The file exists already"), "{e}");
}

#[test]
fn a_missing_file_is_refused_with_its_path() {
    let scratch = Scratch::new("live-lifecycle-open");
    let path = format!("{}\\missing.par", scratch.path().to_str().unwrap());
    assert_eq!(
        prepare_open(&OpenArgs { path: path.clone(), alerts: None }).unwrap_err(),
        format!(
            "`path` does not exist (Solid Edge would show a dialog for a missing file); check \
             the name and the folder. (`path` was \"{path}\"; nothing was sent.)"
        )
    );
}

#[test]
fn open_answers_name_the_id_kind_and_read_only_flag() {
    let opened = Opened {
        id: DocId(3),
        kind: DocumentKind::SheetMetal,
        read_only: Some(true),
        full_path: r"C:\Work\cover.psm".to_owned(),
        already: false,
    };
    assert_eq!(
        open_answer(Ok(opened.clone())).unwrap(),
        "Opened \"C:\\Work\\cover.psm\" as doc-3.\nKind: sheet metal. Read-only: yes.\nIt is \
         read-only: se_save takes it only with `as` and a new file.\n"
    );
    let again = Opened { read_only: Some(false), already: true, ..opened };
    assert_eq!(
        open_answer(Ok(again)).unwrap(),
        "\"C:\\Work\\cover.psm\" is already open as doc-3: this session opened it before, so it \
         was not opened again.\nKind: sheet metal. Read-only: no.\n"
    );
    assert_eq!(
        open_answer(Err(DocumentRefusal::OpenElsewhere)).unwrap_err(),
        DocumentRefusal::OpenElsewhere.to_string()
    );
}

fn saved() -> Saved {
    Saved {
        document: DocId(1),
        saved_as: true,
        expected: r"C:\Work\copy.par".to_owned(),
        dirty: Some(false),
        full_path: Some(r"C:\Work\copy.par".to_owned()),
        file_bytes: Some(2048),
    }
}

#[test]
fn a_save_reports_each_check() {
    assert_eq!(
        save_answer(Ok(saved())).unwrap(),
        "Saved doc-1 as \"C:\\Work\\copy.par\". The open document is now named by the new file; \
         the old file, if any, was left as it was.\nChecks after saving:\n- unsaved changes: \
         none (Dirty is false)\n- full path: \"C:\\Work\\copy.par\", as expected\n- file: 2048 \
         bytes on disk\n"
    );
    let failed = Saved { saved_as: false, dirty: Some(true), file_bytes: None, ..saved() };
    assert_eq!(
        save_answer(Ok(failed)).unwrap_err(),
        "Saved doc-1 to \"C:\\Work\\copy.par\".\nChecks after saving:\n- unsaved changes: STILL \
         THERE (Dirty is true)\n- full path: \"C:\\Work\\copy.par\", as expected\n- file: NOT \
         FOUND on disk\nNot every check passed; look at se_documents and the file before \
         relying on it.\n"
    );
    let refused = save_answer(Err(DocumentRefusal::NeverSaved)).unwrap_err();
    assert!(refused.starts_with("The document was never saved"), "{refused}");
}

#[test]
fn a_dry_run_of_a_save_says_where_it_would_go() {
    let own = SaveSpec { document: DocId(1), target: None };
    assert_eq!(
        save_dry_run(&own),
        "Dry run: doc-1 would be saved to its own file.\nNothing was sent to Solid Edge and \
         nothing changed.\n"
    );
    let new = SaveSpec { document: DocId(2), target: Some(r"C:\Work\b.asm".to_owned()) };
    assert!(save_dry_run(&new).starts_with("Dry run: doc-2 would be saved as the new file"));
}

#[test]
fn a_close_reports_the_changes_and_the_count() {
    let closed = Closed {
        document: DocId(1),
        name: Some("cover.psm".to_owned()),
        full_path: Some(r"C:\Work\cover.psm".to_owned()),
        had_changes: Some(true),
        count_before: Some(3),
        count_after: Some(2),
    };
    assert_eq!(
        close_answer(Ok(closed.clone())).unwrap(),
        "Closed doc-1 (\"C:\\Work\\cover.psm\") without saving; its unsaved changes were \
         discarded.\nOpen documents: 3 before, 2 after.\ndoc-1 and its sketches are no longer \
         registered; the id is not used again.\n"
    );
    let unsaved = Closed { full_path: Some(String::new()), count_after: Some(3), ..closed };
    assert_eq!(
        close_answer(Ok(unsaved)).unwrap_err(),
        "Closed doc-1 (\"cover.psm\") without saving; its unsaved changes were discarded.\nOpen \
         documents: 3 before, 3 after: NOT one less; look at se_documents.\ndoc-1 and its \
         sketches are no longer registered; the id is not used again.\n"
    );
}
