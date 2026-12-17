// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sheet sizes, the scale checks and words, and the PDF path checks of `se_drawing`, on
//! files made at test time in a folder under the system's temporary folder.

use std::fs;

use super::*;

/// A fresh folder of one test (created), and its path as text.
fn folder(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir()
        .join(format!("solidedge-mcp-drawing-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let text = dir.to_str().unwrap().to_owned();
    (dir, text)
}

#[test]
fn every_sheet_has_its_option_label_and_standard() {
    let options: Vec<i64> = SheetSize::ALL.iter().map(|s| s.option()).collect();
    assert_eq!(options, [13, 15, 17, 19, 29, 31, 33, 35]);
    let labels: Vec<&str> = SheetSize::ALL.iter().map(|s| s.label()).collect();
    assert_eq!(labels, ["A", "B", "C", "D", "A4", "A3", "A2", "A1"]);
    assert_eq!(SheetSize::default(), SheetSize::AnsiB);
    assert_eq!(SheetSize::AnsiB.name(), "ANSI B");
    assert_eq!(SheetSize::IsoA3.name(), "ISO A3");
    assert_eq!(SheetSize::AnsiC.background(), "C-Sheet");
    assert_eq!(SheetSize::IsoA4.background(), "A4-Sheet");
    assert_eq!(SheetSize::AnsiD.scales(), ANSI_SCALES);
    assert_eq!(SheetSize::IsoA1.scales(), ISO_SCALES);
    for sheet in SheetSize::ALL {
        let (w, h) = sheet.nominal();
        assert!(w > h, "{sheet:?} is wide");
    }
}

#[test]
fn sheet_labels_parse_ignoring_case_and_blanks() {
    assert_eq!(SheetSize::parse("b"), Some(SheetSize::AnsiB));
    assert_eq!(SheetSize::parse(" a3 "), Some(SheetSize::IsoA3));
    assert_eq!(SheetSize::parse("A"), Some(SheetSize::AnsiA));
    assert_eq!(SheetSize::parse("A0"), None);
    assert_eq!(SheetSize::parse("letter"), None);
}

#[test]
fn scales_are_checked_and_put_in_words() {
    assert_eq!(check_scale(0.5), Ok(0.5));
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e-4, 101.0] {
        let e = check_scale(bad).unwrap_err();
        assert!(e.contains("give paper over model"), "{e}");
    }
    let words: Vec<String> = [0.5, 1.0, 2.0, 0.031_25, 0.02, 0.3].map(scale_label).to_vec();
    assert_eq!(words, ["1:2", "1:1", "2:1", "1:32", "1:50", "0.3"]);
}

#[test]
fn a_new_pdf_in_a_folder_that_exists_is_taken() {
    let (dir, text) = folder("ok");
    for name in ["part.pdf", "Part 2.PDF"] {
        let path = check_pdf_path(&format!("{text}\\{name}")).unwrap();
        assert_eq!(path, dir.join(name));
    }
    assert!(pdf_still_free(&dir.join("part.pdf")).is_ok());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_existing_file_is_refused_and_left_alone() {
    let (dir, text) = folder("exists");
    let file = dir.join("old.pdf");
    fs::write(&file, b"kept").unwrap();
    let e = check_pdf_path(&format!("{text}\\old.pdf")).unwrap_err();
    assert!(e.contains("exists already") && e.contains("never overwrites"), "{e}");
    let e = pdf_still_free(&file).unwrap_err().to_string();
    assert!(e.contains("the PDF was not written") && e.contains("exists already"), "{e}");
    assert_eq!(fs::read(&file).unwrap(), b"kept");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn odd_paths_are_refused() {
    let (dir, text) = folder("odd");
    let cases = [
        ("part.pdf".to_owned(), "absolute path on a drive"),
        ("C:part.pdf".to_owned(), "absolute path on a drive"),
        ("\\\\server\\share\\part.pdf".to_owned(), "absolute path on a drive"),
        ("\\\\?\\C:\\part.pdf".to_owned(), "absolute path on a drive"),
        ("\\\\.\\C:\\part.pdf".to_owned(), "absolute path on a drive"),
        ("\\part.pdf".to_owned(), "absolute path on a drive"),
        (format!("{text}\\..\\part.pdf"), "`.` or `..`"),
        (format!("{text}\\part.txt"), "ending in .pdf"),
        (format!("{text}\\.pdf"), "ending in .pdf"),
        (format!("{text}\\part.pdf:stream"), "cannot hold"),
        (format!("{text}\\pa*rt.pdf"), "cannot hold"),
        (format!("{text}\\part.pdf."), "ends in a dot"),
        (format!("{text}\\CON.pdf"), "reserved device name"),
        (format!("{text}\\com1.pdf"), "reserved device name"),
        (format!("{text}\\Lpt9.pdf"), "reserved device name"),
        (format!("{text}\\missing\\part.pdf"), "folder does not exist"),
        (format!("{text}\\{}.pdf", "x".repeat(MAX_PDF_PATH_BYTES)), "longer than"),
    ];
    for (path, expected) in cases {
        let e = check_pdf_path(&path).unwrap_err();
        assert!(e.contains(expected), "{path}: {e}");
    }
    assert!(check_pdf_path(&format!("{text}\\console.pdf")).is_ok());
    assert!(check_pdf_path(&format!("{text}\\com10.pdf")).is_ok());
    assert!(fs::read_dir(&dir).unwrap().next().is_none(), "nothing was written");
    fs::remove_dir_all(&dir).unwrap();
}
