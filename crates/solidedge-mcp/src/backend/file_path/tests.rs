// SPDX-License-Identifier: MIT OR Apache-2.0
//! The shared path rules with another argument name than `se_drawing`'s, on files made at test
//! time in a scratch folder of each test.

use std::fs;
use std::path::PathBuf;

use super::*;
use crate::scratch::Scratch;

/// A fresh folder of one test and its path as text; the guard removes the folder when dropped.
fn folder(name: &str) -> (Scratch, String) {
    let scratch = Scratch::new(&format!("file-path-test-{name}"));
    let text = scratch.path().to_str().unwrap().to_owned();
    (scratch, text)
}

#[test]
fn the_sentences_name_the_argument_and_the_example() {
    let shape = |text: &str| check_shape(Path::new(text), "as", r"C:\Work\part.par");
    assert_eq!(shape(r"C:\Work\part.par"), Ok(()));
    assert_eq!(
        shape("part.par").unwrap_err(),
        "`as` must be an absolute path on a drive, like C:\\Work\\part.par (no relative, UNC or \
         device path)."
    );
    assert_eq!(shape(r"C:\Work\..\part.par").unwrap_err(), "`as` must not hold `.` or `..` parts.");
    assert_eq!(
        shape(r"C:\Work\pa?rt.par").unwrap_err(),
        "`as` holds a character a file name cannot hold (< > \" | ? * : or a control character)."
    );
    assert_eq!(
        shape(r"C:\Work\part.par ").unwrap_err(),
        "A name in `as` ends in a dot or a blank; Windows drops those."
    );
    assert_eq!(
        shape(r"C:\Work\aux.par").unwrap_err(),
        "`as` uses the reserved device name aux; choose another name."
    );
}

#[test]
fn unc_and_device_paths_are_refused() {
    let odd = [r"\\server\share\a.par", r"\\?\C:\a.par", r"\\.\C:\a.par", r"\a.par", "C:a.par"];
    for text in odd {
        let e = check_shape(Path::new(text), "path", r"C:\Work\part.par").unwrap_err();
        assert!(e.contains("absolute path on a drive"), "{text}: {e}");
    }
}

#[test]
fn extensions_are_compared_without_ascii_case_and_need_a_stem() {
    let kinds = ["par", "asm"];
    assert!(has_extension(Path::new(r"C:\W\a.PAR"), &kinds));
    assert!(has_extension(Path::new(r"C:\W\a.Asm"), &kinds));
    assert!(!has_extension(Path::new(r"C:\W\a.psm"), &kinds));
    assert!(!has_extension(Path::new(r"C:\W\.par"), &kinds));
    assert!(!has_extension(Path::new(r"C:\W\par"), &kinds));
}

#[test]
fn free_names_the_file_and_leaves_an_existing_one_alone() {
    let (_scratch, text) = folder("free");
    let path = PathBuf::from(format!("{text}\\old.par"));
    assert_eq!(free(&path, "file"), Ok(()));
    fs::write(&path, b"kept").unwrap();
    assert_eq!(
        free(&path, "file").unwrap_err(),
        "The file exists already; this server never overwrites a file, so give a new file name."
    );
    assert_eq!(fs::read(&path).unwrap(), b"kept");
}
