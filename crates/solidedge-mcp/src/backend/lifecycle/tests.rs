// SPDX-License-Identifier: MIT OR Apache-2.0
//! The document tools' path checks on files made at test time in a scratch folder of each
//! test, their refusal sentences, and the checks after saving and closing. Names are invented.

use std::fs;

use super::*;
use crate::backend::links::paths::plain;
use crate::scratch::Scratch;

/// A fresh folder of one test and its path as text; the guard removes the folder when dropped.
fn folder(name: &str) -> (Scratch, String) {
    let scratch = Scratch::new(&format!("lifecycle-test-{name}"));
    let text = scratch.path().to_str().unwrap().to_owned();
    (scratch, text)
}

/// The canonical form of the folder `dir` (the temporary folder may be given in short names).
fn canonical(dir: &str) -> String {
    plain(&fs::canonicalize(dir).unwrap()).unwrap()
}

#[test]
fn an_existing_solid_edge_file_opens_by_its_canonical_path() {
    let (_scratch, dir) = folder("open-ok");
    fs::write(format!("{dir}\\Bracket.PAR"), b"invented").unwrap();
    let spec = check_open_path(&format!("  {dir}\\Bracket.PAR ")).unwrap();
    let expected = format!("{}\\Bracket.PAR", canonical(&dir));
    assert!(crate::live::same_file_name(&spec.path, &expected), "{spec:?}");
    assert!(!spec.path.starts_with(r"\\?\"), "{spec:?}");
    assert_eq!(spec.given, format!("{dir}\\Bracket.PAR"));
}

#[test]
fn a_file_that_would_make_solid_edge_show_a_dialog_is_refused() {
    let (_scratch, dir) = folder("open-refused");
    fs::write(format!("{dir}\\empty.asm"), b"").unwrap();
    fs::write(format!("{dir}\\notes.txt"), b"invented").unwrap();
    fs::create_dir(format!("{dir}\\inner.par")).unwrap();
    let cases = [
        (format!("{dir}\\missing.par"), "does not exist"),
        (format!("{dir}\\notes.txt"), "must name a Solid Edge file ending in .par"),
        (format!("{dir}\\empty.asm"), "is an empty file"),
        (format!("{dir}\\inner.par"), "is not a file"),
        (format!("{dir}\\..\\x.par"), "`.` or `..`"),
        (r"\\server\share\a.par".to_owned(), "absolute path on a drive"),
        ("a.par".to_owned(), "absolute path on a drive"),
        (format!("{dir}\\nul.par"), "reserved device name"),
        (format!("{dir}\\{}.par", "x".repeat(MAX_DOCUMENT_PATH_BYTES)), "longer than 1024"),
    ];
    for (path, expected) in cases {
        let e = check_open_path(&path).unwrap_err();
        assert!(e.contains(expected), "{path}: {e}");
    }
}

#[test]
fn a_new_file_with_the_kinds_extension_is_taken() {
    let (_scratch, dir) = folder("save-ok");
    let target = check_save_as_path(&format!("{dir}\\Copy.Par"), DocumentKind::Part).unwrap();
    let expected = format!("{}\\Copy.Par", canonical(&dir));
    assert!(crate::live::same_file_name(&target, &expected), "{target}");
    let drawing = check_save_as_path(&format!("{dir}\\sheet.dft"), DocumentKind::Draft);
    assert!(drawing.is_ok(), "{drawing:?}");
    assert_eq!(still_free(&target), Ok(()));
}

#[test]
fn a_new_file_that_exists_or_has_another_extension_is_refused() {
    let (_scratch, dir) = folder("save-refused");
    fs::write(format!("{dir}\\old.psm"), b"kept").unwrap();
    let sheet = DocumentKind::SheetMetal;
    let cases = [
        (format!("{dir}\\old.psm"), sheet, "The file exists already"),
        (format!("{dir}\\new.par"), sheet, "`as` must end in .psm for this sheet metal document."),
        (format!("{dir}\\missing\\new.psm"), sheet, "folder does not exist"),
        ("new.psm".to_owned(), sheet, "absolute path on a drive, like C:\\Work\\bracket.psm"),
        (format!("{dir}\\new.par"), DocumentKind::PartViewer, "no file extension is known"),
    ];
    for (path, kind, expected) in cases {
        let e = check_save_as_path(&path, kind).unwrap_err();
        assert!(e.contains(expected), "{path}: {e}");
    }
    let taken = format!("{dir}\\old.psm");
    assert_eq!(
        still_free(&taken).unwrap_err().to_string(),
        "Nothing was saved. The file exists already; this server never overwrites a file, so \
         give a new file name."
    );
    assert_eq!(fs::read(&taken).unwrap(), b"kept");
}

#[test]
fn a_local_file_is_not_on_a_network_drive_and_a_unc_path_is() {
    let (_scratch, dir) = folder("network");
    assert!(!own_file_on_network(&format!("{dir}\\gone.par")));
    assert!(own_file_on_network(r"\\server\share\a.par"));
}

#[test]
fn every_kind_that_saves_has_its_own_extension() {
    let pairs = [
        (DocumentKind::Part, Some("par")),
        (DocumentKind::SheetMetal, Some("psm")),
        (DocumentKind::Assembly, Some("asm")),
        (DocumentKind::Draft, Some("dft")),
        (DocumentKind::Weldment, Some("pwd")),
        (DocumentKind::DraftViewer, None),
        (DocumentKind::Other(42), None),
    ];
    for (kind, extension) in pairs {
        assert_eq!(kind_extension(kind), extension, "{kind:?}");
    }
    assert_eq!(kind_from_extension(r"C:\W\a.ASM"), Some(DocumentKind::Assembly));
    assert_eq!(kind_from_extension(r"C:\W\a.txt"), None);
}

#[test]
fn file_sizes_are_read_only_for_files() {
    let (_scratch, dir) = folder("size");
    fs::write(format!("{dir}\\a.par"), b"12345").unwrap();
    assert_eq!(file_size(&format!("{dir}\\a.par")), Some(5));
    assert_eq!(file_size(&format!("{dir}\\b.par")), None);
    assert_eq!(file_size(&dir), None);
}

#[test]
fn the_refusals_say_what_was_not_done_and_what_to_do() {
    let cases = [
        (
            DocumentRefusal::OpenElsewhere,
            "The file is already open in Solid Edge; this server only handles documents it \
             opened itself, so it was not opened again or registered.",
        ),
        (
            DocumentRefusal::PartialList { total: 4, read: 3 },
            "The paths of the open documents could not all be read (3 of 4), so whether the \
             file is open already cannot be told; it was not opened.",
        ),
        (
            DocumentRefusal::NeverSaved,
            "The document was never saved, so it has no file yet (Solid Edge would show its \
             Save As dialog); give `as` with a new file name.",
        ),
        (
            DocumentRefusal::ReadOnly { known: true },
            "The document is read-only (Solid Edge would show \"Cannot save the file\"); give \
             `as` with a new file name.",
        ),
        (
            DocumentRefusal::Unsaved { known: true },
            "The document has changes that are not saved; save them with se_save first, or \
             pass `discard: true` to close it without them.",
        ),
    ];
    for (refusal, text) in cases {
        assert_eq!(refusal.to_string(), text);
    }
    assert!(DocumentRefusal::RegistryFull.to_string().contains("already holds 6 documents"));
    assert!(DocumentRefusal::OnNetwork.to_string().contains("network drive"));
    assert!(DocumentRefusal::Unsaved { known: false }.to_string().contains("did not say"));
}

#[test]
fn saving_is_verified_by_dirty_path_and_file_and_closing_by_the_count() {
    let saved = Saved {
        document: DocId(1),
        saved_as: false,
        expected: r"C:\Work\a.par".to_owned(),
        dirty: Some(false),
        full_path: Some(r"c:\work\A.PAR".to_owned()),
        file_bytes: Some(10),
    };
    assert!(saved.path_matches() && saved.verified());
    assert!(!Saved { dirty: None, ..saved.clone() }.verified());
    assert!(!Saved { file_bytes: Some(0), ..saved.clone() }.verified());
    assert!(!Saved { full_path: Some(r"C:\Work\b.par".to_owned()), ..saved }.verified());
    let closed = Closed {
        document: DocId(1),
        name: None,
        full_path: None,
        had_changes: Some(false),
        count_before: Some(3),
        count_after: Some(2),
    };
    assert!(closed.count_dropped());
    assert!(!Closed { count_after: Some(3), ..closed.clone() }.count_dropped());
    assert!(!Closed { count_after: None, ..closed }.count_dropped());
}
