// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_selection` text, written out by hand. Names are invented; the type numbers are the type
//! libraries' (see `backend/selection.rs`).

use super::*;
use crate::backend::DocumentKind;
use crate::backend::properties::DocumentHeader;

fn frame() -> DocumentHeader {
    DocumentHeader { name: Some("Frame.asm".to_owned()), kind: Some(DocumentKind::Assembly) }
}

fn item(position: usize, type_number: Option<i64>, name: Option<&str>) -> SelectedItem {
    SelectedItem { position, read: true, type_number, name: name.map(Text::new) }
}

fn unread(position: usize) -> SelectedItem {
    SelectedItem { position, ..SelectedItem::default() }
}

fn read(total: usize, offset: usize, items: Vec<SelectedItem>) -> DocumentRead<Selection> {
    let unreadable = items.iter().filter(|i| !i.read).count();
    DocumentRead::Read { document: frame(), data: Selection { total, offset, items, unreadable } }
}

#[test]
fn the_selection_with_words_names_and_raw_numbers() {
    let all = read(
        4,
        0,
        vec![
            item(0, Some(-1_879_909_117), Some("Bolt.par:1")),
            item(1, Some(732_824_896), Some("Front")),
            item(2, Some(7), None),
            item(3, None, Some("")),
        ],
    );
    assert_eq!(
        selection(&all, 24_000).unwrap(),
        "Selection in \"Frame.asm\" (assembly): 4 objects selected\n\
         - 1 \"Bolt.par:1\": part occurrence\n\
         - 2 \"Front\": reference plane\n\
         - 3 (unnamed): object type 7\n\
         - 4 (unnamed): type unknown\n\
         \"object type N\" is a type number this server has no word for; se_api_enum with \
         `value` set to it names the constant.\n"
    );
}

#[test]
fn empty_past_the_end_and_a_window() {
    assert_eq!(
        selection(&read(0, 0, vec![]), 24_000).unwrap(),
        "Nothing is selected in \"Frame.asm\" (assembly).\n"
    );
    assert_eq!(
        selection(&read(1, 4, vec![]), 24_000).unwrap(),
        "1 object is selected in \"Frame.asm\" (assembly); none at offset 4 (offsets run from 0 \
         to 0).\n"
    );
    let window = read(5, 1, vec![item(1, Some(1_689_979_564), Some("Sketch 2"))]);
    assert_eq!(
        selection(&window, 24_000).unwrap(),
        "Selection in \"Frame.asm\" (assembly): 5 objects selected; object 2 (offset 1)\n\
         - 2 \"Sketch 2\": sketch\n\
         More: objects 3 to 5 are not shown; call again with offset=2.\n"
    );
}

#[test]
fn unreadable_objects_keep_their_place_and_an_all_unreadable_window_goes_on() {
    let window = read(9, 3, vec![unread(3), unread(4)]);
    assert_eq!(
        selection(&window, 24_000).unwrap(),
        "Selection in \"Frame.asm\" (assembly): 9 objects selected; objects 4 to 5 (offset 3)\n\
         - 4 (Solid Edge did not return this object)\n\
         - 5 (Solid Edge did not return this object)\n\
         More: objects 6 to 9 are not shown; call again with offset=5.\n\
         2 objects shown could not be read; each keeps its place.\n"
    );
}

#[test]
fn a_page_cut_by_the_size_cap_goes_on_after_the_last_row_shown() {
    let items: Vec<SelectedItem> = (0..300)
        .map(|i| item(i, Some(732_824_896), Some(&format!("{i:03}{}", "N".repeat(200)))))
        .collect();
    let text = selection(&read(300, 0, items), 24_000).unwrap();
    assert!(text.chars().count() <= 24_000);
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 50 && rows < 300, "{rows}");
    assert!(
        text.ends_with(&format!(
            "More: objects {} to 300 are not shown (this answer reached its size limit); call \
             again with offset={rows}.\n",
            rows + 1
        )),
        "{text}"
    );
    assert!(text.starts_with(&format!(
        "Selection in \"Frame.asm\" (assembly): 300 objects selected; objects 1 to {rows} \
         (offset 0)\n"
    )));
}

#[test]
fn odd_names_are_escaped_and_cut() {
    let odd = read(
        2,
        0,
        vec![
            item(0, Some(732_824_896), Some("Bell\u{7}\"x\"")),
            item(1, Some(732_824_896), Some(&"L".repeat(300))),
        ],
    );
    let text = selection(&odd, 24_000).unwrap();
    assert!(text.contains("- 1 \"Bell\\u{7}\\\"x\\\"\": reference plane\n"), "{text}");
    assert!(text.contains(&format!("- 2 \"{}... (300 characters in all)\"", "L".repeat(260))));
    assert!(text.chars().all(|c| !c.is_control() || c == '\n'), "{text:?}");
}

#[test]
fn no_active_document_and_a_viewer_are_errors() {
    assert!(
        selection(&DocumentRead::NoActiveDocument, 24_000)
            .unwrap_err()
            .starts_with("No document is active in Solid Edge.")
    );
    let viewer = DocumentRead::WrongKind {
        document: DocumentHeader {
            name: Some("Look.dft".to_owned()),
            kind: Some(DocumentKind::DraftViewer),
        },
    };
    assert_eq!(
        selection(&viewer, 24_000).unwrap_err(),
        "\"Look.dft\" (draft viewer) cannot be read by se_selection: it reads documents of every \
         type except the viewer types and the unspecified type."
    );
}
