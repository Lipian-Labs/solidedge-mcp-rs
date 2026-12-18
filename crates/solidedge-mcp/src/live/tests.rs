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

fn whole(items: Vec<DocumentInfo>) -> DocumentList {
    DocumentList { total: items.len(), offset: 0, items, unreadable: 0 }
}

fn list() -> DocumentList {
    whole(vec![
        doc("Widget.par", DocumentKind::Part, (true, true, false), "C:\\Work\\Widget.par"),
        doc("Frame.asm", DocumentKind::Assembly, (false, false, false), "C:\\Work\\Frame.asm"),
        doc("frame.ASM", DocumentKind::Assembly, (false, false, true), "D:\\Old\\frame.ASM"),
        doc("Sheet1", DocumentKind::Other(42), (false, false, false), ""),
    ])
}

const FACTS: ServerFacts<'static> = ServerFacts {
    mode: Mode::ReadOnly,
    index: IndexState::Present,
    build_command: "solidedge-mcp index build",
    audit: None,
    alerts: None,
};

fn modal(title: &str) -> DialogInfo {
    DialogInfo::Modal { title: title.to_owned(), title_cut: false, class: "#32770".to_owned() }
}

fn app() -> AppStatus {
    AppStatus {
        name: Some("Solid Edge".to_owned()),
        version: Some("1.2.3".to_owned()),
        visible: Some(true),
        document_count: Some(4),
        active: ActiveDocument::Some {
            name: Some("Widget.par".to_owned()),
            kind: Some(DocumentKind::Part),
        },
        dialog: DialogInfo::None,
    }
}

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
    assert_eq!(
        status(&Ok(app()), None, &FACTS).unwrap(),
        "Solid Edge: running, attached.\n\
         Application: Solid Edge, version 1.2.3\n\
         Visible: yes\n\
         Active document: \"Widget.par\" (part)\n\
         Open documents: 4\n\
         Dialog: none open\n\
         Permission mode: readonly\n\
         API index: present (the se_api_* lookup tools answer from it)\n\
         Audit log: off\n\
         Next: se_documents lists the open documents; se_document shows one (the active one by \
         default) with its full path.\n"
    );
}

#[test]
fn status_names_the_audit_log_folder() {
    let folder = std::path::PathBuf::from(r"C:\Local\solidedge-mcp-rs\audit");
    let facts = ServerFacts { audit: Some(folder.as_path()), ..FACTS };
    let text = status(&Ok(app()), None, &facts).unwrap();
    assert!(
        text.contains(
            "API index: present (the se_api_* lookup tools answer from it)\n\
             Audit log: C:\\Local\\solidedge-mcp-rs\\audit\n\
             Next: "
        ),
        "{text}"
    );
}

#[test]
fn status_says_whether_alerts_are_on_after_the_audit_log() {
    let facts = ServerFacts { alerts: Some("off (a write call turns them back on)"), ..FACTS };
    let text = status(&Ok(app()), None, &facts).unwrap();
    assert!(
        text.contains(
            "Audit log: off\n\
             Alerts: off (a write call turns them back on)\n\
             Next: "
        ),
        "{text}"
    );
    let gone = BackendError::NotRunning { detail: "invented".to_owned() };
    let facts = ServerFacts { alerts: Some("unknown (not attached to Solid Edge)"), ..FACTS };
    let text = status(&Err(gone), None, &facts).unwrap();
    let tail = "Audit log: off\nAlerts: unknown (not attached to Solid Edge)\n";
    assert!(text.ends_with(tail), "{text}");
}

#[test]
fn status_shows_each_dialog_state() {
    let line = |dialog: DialogInfo| {
        let text = status(&Ok(AppStatus { dialog, ..app() }), None, &FACTS).unwrap();
        text.lines().find(|l| l.starts_with("Dialog: ")).unwrap().to_owned()
    };
    assert_eq!(
        line(modal("Save As")),
        "Dialog: a dialog titled \"Save As\" (window class #32770) is open; Solid Edge waits \
         until it is closed"
    );
    assert_eq!(
        line(DialogInfo::Modal {
            title: "Odd\u{7}\"title".to_owned(),
            title_cut: true,
            class: "Cls\u{1b}".to_owned()
        }),
        "Dialog: a dialog titled \"Odd\\u{7}\\\"title...\" (window class Cls\\u{1b}) is open; \
         Solid Edge waits until it is closed"
    );
    assert_eq!(line(DialogInfo::Disabled), "Dialog: none found, but the main window is disabled");
    assert_eq!(line(DialogInfo::Hung), "Dialog: unknown; the main window is not responding");
    assert_eq!(
        line(DialogInfo::Unknown { reason: "the session is not attached".to_owned() }),
        "Dialog: unknown (the session is not attached)"
    );
}

#[test]
fn status_with_unknown_fields_and_no_index() {
    let unknown = AppStatus {
        name: None,
        version: None,
        visible: None,
        document_count: None,
        active: ActiveDocument::Unknown,
        dialog: DialogInfo::None,
    };
    let facts = ServerFacts { mode: Mode::Engineer, index: IndexState::Missing, ..FACTS };
    assert_eq!(
        status(&Ok(unknown), None, &facts).unwrap(),
        "Solid Edge: running, attached.\n\
         Application: unknown, version unknown\n\
         Visible: unknown\n\
         Active document: unknown\n\
         Open documents: unknown\n\
         Dialog: none open\n\
         Permission mode: engineer\n\
         API index: not built yet; build it with: solidedge-mcp index build\n\
         Audit log: off\n\
         Next: se_documents lists the open documents; se_document shows one (the active one by \
         default) with its full path.\n"
    );
    let idle = AppStatus {
        visible: Some(false),
        document_count: Some(0),
        active: ActiveDocument::None,
        ..app()
    };
    let text =
        status(&Ok(idle), None, &ServerFacts { index: IndexState::Unreadable, ..FACTS }).unwrap();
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
        status(&not_running, None, &FACTS).unwrap(),
        "Solid Edge: not running (no running Solid Edge to attach to).\n\
         Start Solid Edge, then call se_status again; this server never starts it.\n\
         Permission mode: readonly\n\
         API index: present (the se_api_* lookup tools answer from it)\n\
         Audit log: off\n"
    );
    let busy = Err(BackendError::Busy { detail: "it refused Application.Name for 4500 ms".into() });
    assert_eq!(
        status(&busy, Some(&modal("Save As")), &FACTS).unwrap(),
        "Solid Edge: busy (it refused Application.Name for 4500 ms).\n\
         Solid Edge is showing a dialog titled \"Save As\" (window class #32770); close it, then \
         try again.\n\
         Permission mode: readonly\n\
         API index: present (the se_api_* lookup tools answer from it)\n\
         Audit log: off\n"
    );
    let timeout = Err(BackendError::Timeout {
        what: "Application.Name".into(),
        waited: Duration::from_millis(1500),
    });
    assert!(status(&timeout, Some(&DialogInfo::None), &FACTS).unwrap().starts_with(
        "Solid Edge: no answer to Application.Name within 1500 ms (SE_MCP_TIMEOUT_MS).\nNo \
             dialog was detected; it may be busy with a long operation. Try again when it is \
             idle.\n"
    ));
    let gone = Err(BackendError::Disconnected { detail: "while reading Application.Name".into() });
    assert!(status(&gone, None, &FACTS).unwrap().starts_with(
        "Solid Edge: connection lost (while reading Application.Name).\nIt may have closed. Call \
         se_status again: it attaches again when Solid Edge is running.\n"
    ));
    let failed = Err(BackendError::Failed { cause: "it broke".into() });
    assert_eq!(
        status(&failed, None, &FACTS).unwrap_err(),
        "The call to Solid Edge failed: it broke."
    );
}

#[test]
fn unresponsive_errors_say_what_the_probe_found_and_nothing_more() {
    let busy = BackendError::Busy { detail: "it refused Documents.Count for 900 ms".into() };
    let said = |dialog: DialogInfo| error_text(&busy, Some(&dialog));
    assert_eq!(
        said(modal("Unsaved \u{202e}changes")),
        "Solid Edge is busy (it refused Documents.Count for 900 ms). Solid Edge is showing a \
         dialog titled \"Unsaved \\u{202e}changes\" (window class #32770); close it, then try \
         again."
    );
    assert_eq!(
        said(DialogInfo::Disabled),
        "Solid Edge is busy (it refused Documents.Count for 900 ms). Its main window is \
         disabled, though no dialog of it was found; finish what is open in Solid Edge, then \
         try again."
    );
    assert_eq!(
        said(DialogInfo::Hung),
        "Solid Edge is busy (it refused Documents.Count for 900 ms). Its main window is not \
         responding; wait until it responds, then try again."
    );
    for dialog in [
        DialogInfo::None,
        DialogInfo::Hung,
        DialogInfo::Disabled,
        DialogInfo::Unknown { reason: "x".into() },
    ] {
        assert!(!said(dialog.clone()).contains("showing"), "{dialog:?}");
    }
    assert_eq!(
        said(DialogInfo::Unknown { reason: "the session is not attached".into() }),
        "Solid Edge is busy (it refused Documents.Count for 900 ms). Whether a dialog is open is \
         unknown (the session is not attached). Try again when it is idle."
    );
    // Other errors get no dialog sentence.
    let gone = BackendError::Disconnected { detail: "x".into() };
    assert_eq!(error_text(&gone, Some(&DialogInfo::Hung)), gone.to_string());
}

#[test]
fn documents_list_names_types_and_flags() {
    assert_eq!(
        documents(&list(), 24_000),
        "4 open documents:\n\
         - \"Widget.par\": part, active, modified\n\
         - \"Frame.asm\": assembly\n\
         - \"frame.ASM\": assembly, read-only\n\
         - \"Sheet1\": type 42\n\
         Next: se_document with `name` shows one document with its full path.\n"
    );
    let unknown =
        DocumentList { total: 1, offset: 0, items: vec![DocumentInfo::default()], unreadable: 1 };
    assert_eq!(
        documents(&unknown, 24_000),
        "1 open document:\n\
         - (name unknown): type unknown, active unknown, modified unknown, read-only unknown\n\
         Next: se_document with `name` shows one document with its full path.\n"
    );
    assert_eq!(
        documents(&DocumentList::default(), 24_000),
        "No documents are open in Solid Edge.\n"
    );
}

#[test]
fn a_window_says_which_documents_it_holds_and_the_next_offset() {
    let mut window = list();
    window.total = 250;
    window.offset = 200;
    assert_eq!(
        documents(&window, 24_000),
        "250 open documents; documents 201 to 204 (offset 200):\n\
         - \"Widget.par\": part, active, modified\n\
         - \"Frame.asm\": assembly\n\
         - \"frame.ASM\": assembly, read-only\n\
         - \"Sheet1\": type 42\n\
         More: documents 205 to 250 are not shown; call again with offset=204.\n\
         Next: se_document with `name` shows one document with its full path.\n"
    );
    window.offset = 246;
    assert!(documents(&window, 24_000).starts_with("250 open documents; documents 247 to 250"));
    assert!(!documents(&window, 24_000).contains("More:"));
    let past = DocumentList { total: 3, offset: 7, items: Vec::new(), unreadable: 0 };
    assert_eq!(
        documents(&past, 24_000),
        "3 open documents; none at offset 7 (offsets run from 0 to 2).\n"
    );
}

#[test]
fn the_size_cap_cuts_on_a_row_and_keeps_the_footer() {
    let items: Vec<DocumentInfo> = (0..200)
        .map(|i| {
            let name = format!("{i:03}{}", "N".repeat(197));
            doc(&name, DocumentKind::Part, (false, false, false), "")
        })
        .collect();
    let mut window = whole(items);
    window.total = 450;
    window.offset = 50;
    let text = documents(&window, 24_000);
    assert!(text.chars().count() <= 24_000, "{}", text.chars().count());
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 50 && rows < 200, "{rows}");
    // Every row is whole: a name of 200 characters in quotes, then its type.
    assert!(text.lines().filter(|l| l.starts_with("- ")).all(|l| l.ends_with("\": part")));
    let next = 50 + rows;
    assert!(
        text.starts_with(&format!("450 open documents; documents 51 to {next} (offset 50):\n")),
        "{}",
        text.lines().next().unwrap()
    );
    assert!(
        text.ends_with(&format!(
            "More: documents {} to 450 are not shown (this answer reached its size limit); call \
             again with offset={next}.\nNext: se_document with `name` shows one document with \
             its full path.\n",
            next + 1
        )),
        "{}",
        &text[text.len() - 300..]
    );
    // The last row printed is the one before the next offset.
    let last = text.lines().rfind(|l| l.starts_with("- ")).unwrap();
    assert!(last.starts_with(&format!("- \"{:03}", next - 51)), "{last}");
    // A tiny budget still shows one row and the footer.
    let tiny = documents(&window, 10);
    assert_eq!(tiny.lines().filter(|l| l.starts_with("- ")).count(), 1);
    assert!(tiny.contains("call again with offset=51."), "{tiny}");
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
fn a_single_name_match_in_an_incomplete_list_is_not_unique() {
    // Cut: 4 read of 6 open.
    let mut cut = list();
    cut.total = 6;
    assert_eq!(
        select(&cut, "widget.par").unwrap_err(),
        "\"widget.par\" matches one open document, but only 4 of the 6 open documents were \
         searched, so another may have the same name. Call again with `name` set to its full \
         path: C:\\Work\\Widget.par"
    );
    // A full path is still unique.
    assert_eq!(select(&cut, "C:\\Work\\Widget.par").unwrap().name.as_deref(), Some("Widget.par"));
    assert!(
        select(&cut, "Bracket.par")
            .unwrap_err()
            .contains(" Only 4 of the 6 open documents were searched. Names are compared"),
    );
    // One document could not be read, one name is unknown.
    let mut gaps = list();
    gaps.items.push(DocumentInfo::default());
    gaps.items.push(DocumentInfo {
        name: None,
        ..doc("x", DocumentKind::Part, (false, false, false), "C:\\x")
    });
    gaps.total = 6;
    gaps.unreadable = 1;
    assert_eq!(
        select(&gaps, "Sheet1").unwrap_err(),
        "\"Sheet1\" matches one open document, but only 4 of the 6 open documents were searched \
         (2 could not be read), so another may have the same name. Call again with `name` set \
         to its full path: none (never saved)"
    );
    // Complete lists keep working.
    assert!(list().is_complete());
    assert_eq!(select(&list(), "sheet1").unwrap().name.as_deref(), Some("Sheet1"));
}

#[test]
fn select_lists_at_most_twenty_names() {
    let items: Vec<DocumentInfo> = (0..30)
        .map(|i| doc(&format!("P{i}.par"), DocumentKind::Part, (false, false, false), "C:\\p"))
        .collect();
    let docs = DocumentList { total: 40, offset: 0, items, unreadable: 0 };
    let err = select(&docs, "none.par").unwrap_err();
    assert!(err.contains("\"P19.par\" and 20 more."), "{err}");
    assert!(!err.contains("P20.par"), "{err}");
    assert!(err.contains("Only 30 of the 40 open documents were searched."), "{err}");
    let same: Vec<DocumentInfo> =
        (0..25).map(|_| doc("Same.par", DocumentKind::Part, (false, false, false), "")).collect();
    let err = select(&whole(same), "same.par").unwrap_err();
    assert!(err.starts_with("\"same.par\" names 25 open documents."), "{err}");
    assert!(
        err.contains("- (never saved: no full path; close or save one to tell them apart)\n"),
        "{err}"
    );
    assert!(err.ends_with("and 5 more.\n"), "{err}");
}
