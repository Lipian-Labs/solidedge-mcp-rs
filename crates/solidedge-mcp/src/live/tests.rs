// SPDX-License-Identifier: MIT OR Apache-2.0
//! The live tools' text, written out by hand.

use std::time::Duration;

use super::*;

fn doc(name: &str, kind: DocumentKind, flags: (bool, bool, bool), path: &str) -> DocumentInfo {
    DocumentInfo {
        name: Some(name.to_owned()),
        kind: Some(kind),
        active: Some(flags.0),
        modified: Some(flags.1),
        read_only: Some(flags.2),
        full_path: Some(path.to_owned()),
    }
}

fn list() -> DocumentList {
    DocumentList {
        total: 4,
        items: vec![
            doc("Widget.par", DocumentKind::Part, (true, true, false), "C:\\Work\\Widget.par"),
            doc("Frame.asm", DocumentKind::Assembly, (false, false, false), "C:\\Work\\Frame.asm"),
            doc("frame.ASM", DocumentKind::Assembly, (false, false, true), "D:\\Old\\frame.ASM"),
            doc("Sheet1", DocumentKind::Other(42), (false, false, false), ""),
        ],
    }
}

const FACTS: ServerFacts<'static> = ServerFacts {
    mode: Mode::ReadOnly,
    index: IndexState::Present,
    build_command: "solidedge-mcp index build",
};

#[test]
fn file_names_compare_like_windows() {
    assert!(same_file_name("Widget.PAR", "widget.par"));
    assert!(same_file_name("C:/Work/a.par", "c:\\WORK\\A.PAR"));
    assert!(same_file_name("Ärger.par", "ärger.PAR"));
    assert!(!same_file_name("Widget.par", "Widget.par "));
    // Simple case mapping only: "ß" stays itself instead of becoming "SS".
    assert!(!same_file_name("Straße", "STRASSE"));
}

#[test]
fn odd_names_are_escaped_and_capped() {
    assert_eq!(safe_text("a\u{1b}[31mb\"c\u{202e}d", 100), "a\\u{1b}[31mb\\\"c\\u{202e}d");
    assert_eq!(safe_text("abcdef", 3), "abc... (6 characters in all)");
    assert_eq!(quoted_name(Some("Tab\tName")), "\"Tab\\u{9}Name\"");
    assert_eq!(quoted_name(None), "(name unknown)");
}

#[test]
fn status_running() {
    let app = AppStatus {
        name: Some("Solid Edge".to_owned()),
        version: Some("1.2.3".to_owned()),
        visible: Some(true),
        document_count: Some(4),
        active: ActiveDocument::Some {
            name: Some("Widget.par".to_owned()),
            kind: Some(DocumentKind::Part),
        },
    };
    assert_eq!(
        status(&Ok(app), &FACTS).unwrap(),
        "Solid Edge: running, attached.\n\
         Application: Solid Edge, version 1.2.3\n\
         Visible: yes\n\
         Active document: \"Widget.par\" (part)\n\
         Open documents: 4\n\
         Permission mode: readonly\n\
         API index: present (the se_api_* lookup tools answer from it)\n\
         Next: se_documents lists the open documents; se_document shows one (the active one by \
         default) with its full path.\n"
    );
}

#[test]
fn status_with_unknown_fields_and_no_index() {
    let app = AppStatus {
        name: None,
        version: None,
        visible: None,
        document_count: None,
        active: ActiveDocument::Unknown,
    };
    let facts = ServerFacts { mode: Mode::Engineer, index: IndexState::Missing, ..FACTS };
    assert_eq!(
        status(&Ok(app), &facts).unwrap(),
        "Solid Edge: running, attached.\n\
         Application: unknown, version unknown\n\
         Visible: unknown\n\
         Active document: unknown\n\
         Open documents: unknown\n\
         Permission mode: engineer\n\
         API index: not built yet; build it with: solidedge-mcp index build\n\
         Next: se_documents lists the open documents; se_document shows one (the active one by \
         default) with its full path.\n"
    );
    let app = AppStatus {
        name: Some("SE".to_owned()),
        version: Some("9".to_owned()),
        visible: Some(false),
        document_count: Some(0),
        active: ActiveDocument::None,
    };
    let text = status(&Ok(app), &ServerFacts { index: IndexState::Unreadable, ..FACTS }).unwrap();
    assert!(text.contains("Visible: no\nActive document: none\nOpen documents: 0\n"), "{text}");
    assert!(
        text.contains(
            "API index: unreadable or built by another version; rebuild it with: solidedge-mcp \
             index build\n"
        ),
        "{text}"
    );
}

#[test]
fn status_not_running_busy_timeout_disconnected() {
    let not_running =
        Err(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    assert_eq!(
        status(&not_running, &FACTS).unwrap(),
        "Solid Edge: not running (no running Solid Edge to attach to).\n\
         Start Solid Edge, then call se_status again; this server never starts it.\n\
         Permission mode: readonly\n\
         API index: present (the se_api_* lookup tools answer from it)\n"
    );
    let busy = Err(BackendError::Busy { detail: "an earlier call (Name) did not return".into() });
    assert!(status(&busy, &FACTS).unwrap().starts_with(
        "Solid Edge: busy (an earlier call (Name) did not return).\nIt may be working or showing \
         a dialog. Finish or close what is open in Solid Edge, then call se_status again.\n"
    ));
    let timeout = Err(BackendError::Timeout {
        what: "Application.Name".into(),
        waited: Duration::from_millis(1500),
    });
    assert!(status(&timeout, &FACTS).unwrap().starts_with(
        "Solid Edge: no answer to Application.Name within 1500 ms (SE_MCP_TIMEOUT_MS).\nIt may be \
         busy or showing a dialog; call se_status again when it is idle.\n"
    ));
    let gone = Err(BackendError::Disconnected { detail: "while reading Application.Name".into() });
    assert!(status(&gone, &FACTS).unwrap().starts_with(
        "Solid Edge: connection lost (while reading Application.Name).\nIt may have closed. Call \
         se_status again: it attaches again when Solid Edge is running.\n"
    ));
    let failed = Err(BackendError::Failed { cause: "it broke".into() });
    assert_eq!(status(&failed, &FACTS).unwrap_err(), "The call to Solid Edge failed: it broke.");
}

#[test]
fn documents_list_names_types_and_flags() {
    assert_eq!(
        documents(&list(), 1000),
        "4 open documents:\n\
         - \"Widget.par\": part, active, modified\n\
         - \"Frame.asm\": assembly\n\
         - \"frame.ASM\": assembly, read-only\n\
         - \"Sheet1\": type 42\n\
         Next: se_document with `name` shows one document with its full path.\n"
    );
    let unknown = DocumentList { total: 1, items: vec![DocumentInfo::default()] };
    assert_eq!(
        documents(&unknown, 1000),
        "1 open document:\n\
         - (name unknown): type unknown, active unknown, modified unknown, read-only unknown\n\
         Next: se_document with `name` shows one document with its full path.\n"
    );
    assert_eq!(documents(&DocumentList::default(), 1000), "No documents are open in Solid Edge.\n");
}

#[test]
fn a_cut_list_says_how_to_see_more() {
    let mut cut = list();
    cut.total = 250;
    let text = documents(&cut, 1000);
    assert!(
        text.contains(
            "Showing the first 4 of 250. Call again with a larger `limit` (at most 1000) to see \
             more.\n"
        ),
        "{text}"
    );
    let text = documents(&cut, 4);
    assert!(
        text.contains("Showing the first 4 of 250; that is the most one call lists.\n"),
        "{text}"
    );
}

#[test]
fn one_document_with_its_path() {
    assert_eq!(
        document(&list().items[0]),
        "Document \"Widget.par\"\n\
         Type: part\n\
         Active: yes\n\
         Modified: yes\n\
         Read-only: no\n\
         Full path: C:\\Work\\Widget.par\n"
    );
    let never_saved = &list().items[3];
    assert!(document(never_saved).ends_with("Full path: none (never saved)\n"));
    assert!(document(&DocumentInfo::default()).ends_with(
        "Type: type unknown\nActive: unknown\nModified: unknown\nRead-only: unknown\nFull path: \
         unknown\n"
    ));
}

#[test]
fn select_by_name_or_full_path() {
    let docs = list();
    assert_eq!(select(&docs, "WIDGET.PAR").unwrap().name.as_deref(), Some("Widget.par"));
    assert_eq!(select(&docs, "d:/old/FRAME.asm").unwrap().read_only, Some(true));
    assert_eq!(
        select(&docs, "frame.asm").unwrap_err(),
        "\"frame.asm\" names 2 open documents. Call again with `name` set to one of their full \
         paths:\n- C:\\Work\\Frame.asm\n- D:\\Old\\frame.ASM\n"
    );
    assert_eq!(
        select(&docs, "Widget").unwrap_err(),
        "No open document is named \"Widget\". Open documents: \"Widget.par\", \"Frame.asm\", \
         \"frame.ASM\", \"Sheet1\". Names are compared whole, ignoring case; se_documents lists \
         them."
    );
    assert_eq!(
        select(&DocumentList::default(), "x\u{7}").unwrap_err(),
        "No open document is named \"x\\u{7}\": no documents are open in Solid Edge."
    );
}

#[test]
fn select_lists_at_most_twenty_names() {
    let items: Vec<DocumentInfo> = (0..30)
        .map(|i| doc(&format!("P{i}.par"), DocumentKind::Part, (false, false, false), "C:\\p"))
        .collect();
    let docs = DocumentList { total: 40, items };
    let err = select(&docs, "none.par").unwrap_err();
    assert!(err.contains("\"P19.par\" and 20 more."), "{err}");
    assert!(!err.contains("P20.par"), "{err}");
    assert!(err.contains("Only the first 30 of 40 open documents were searched."), "{err}");
    let same: Vec<DocumentInfo> =
        (0..25).map(|_| doc("Same.par", DocumentKind::Part, (false, false, false), "")).collect();
    let err = select(&DocumentList { total: 25, items: same }, "same.par").unwrap_err();
    assert!(err.starts_with("\"same.par\" names 25 open documents."), "{err}");
    assert!(err.contains("- (full path unknown)\n"), "{err}");
    assert!(err.ends_with("and 5 more.\n"), "{err}");
}
