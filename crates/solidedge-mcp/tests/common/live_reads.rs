// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared helpers of the read-only real-data tests that check the live tools on the documents
//! open in the running Solid Edge (`live_*_real.rs`). Included with
//! `#[path = "common/live_reads.rs"] mod reads;` so each test crate takes only this file, not
//! the index-build helpers of `common/mod.rs`.
//!
//! Nothing here starts Solid Edge or opens, activates, saves, closes or changes a document:
//! every helper only lists documents or prints what a read answered. Names and paths are
//! printed as lengths; [`show_names`] lets a run on the user's own scratch documents print
//! names too.
#![cfg(test)]
#![allow(dead_code)]

use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocumentKind, DocumentList, DocumentRead, DocumentRef,
    ErrorKind, ListOptions, type_word,
};

/// The most open documents a test lists.
pub(crate) const LIST_LIMIT: usize = 50;
/// The variable that, set to `1`, makes the tests print names and formulas as well as their
/// lengths. Only for the user's own scratch documents; unset, only lengths are printed.
pub(crate) const SHOW_NAMES_ENV: &str = "SE_MCP_REAL_SHOW_NAMES";
/// Milliseconds in a second.
const MS_PER_S: f64 = 1000.0;

/// `took` in milliseconds.
pub(crate) fn ms(took: Duration) -> f64 {
    took.as_secs_f64() * MS_PER_S
}

/// Stop on anything that is not an answer, saying why: `None` when Solid Edge is not running
/// (the test then passes), a panic, without retrying, on any other error.
pub(crate) fn stop_on<T>(
    label: &str,
    took: Duration,
    result: Result<T, BackendError>,
) -> Option<T> {
    match result {
        Ok(value) => {
            println!("{label}: {:.1} ms", ms(took));
            Some(value)
        }
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("{label}: Solid Edge not running; nothing else is read");
            None
        }
        Err(e) => panic!(
            "{label} failed after {} ms (kind {:?}), stopping without retrying",
            took.as_millis(),
            e.kind()
        ),
    }
}

/// [`stop_on`] for one timed backend call.
pub(crate) fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> Option<T> {
    let started = Instant::now();
    let result = call();
    stop_on(label, started.elapsed(), result)
}

/// The session holds no object handle after `what`.
pub(crate) fn assert_released(backend: &ComBackend, what: &str) {
    assert_eq!(backend.live_handles().unwrap(), Some(0), "{what} left handles behind");
}

/// Whether [`SHOW_NAMES_ENV`] is `1`.
pub(crate) fn show_names() -> bool {
    std::env::var(SHOW_NAMES_ENV).is_ok_and(|v| v.trim() == "1")
}

/// A document kind in words, "unknown" when Solid Edge did not say.
pub(crate) fn kind_label(kind: Option<DocumentKind>) -> String {
    kind.map_or_else(|| "unknown".to_owned(), |k| k.label())
}

/// The length of a text in characters.
pub(crate) fn chars(text: Option<&str>) -> Option<usize> {
    text.map(|t| t.chars().count())
}

/// The first [`LIST_LIMIT`] open documents with their paths, their kinds printed; `None`
/// when Solid Edge is not running.
pub(crate) fn list_documents(backend: &ComBackend) -> Option<DocumentList> {
    let options = ListOptions { offset: 0, limit: LIST_LIMIT, with_paths: true };
    let list = timed("documents", || backend.documents(options))?;
    let kinds: Vec<String> = list.items.iter().map(|d| kind_label(d.kind)).collect();
    println!("  {} open: {kinds:?}", list.total);
    assert_released(backend, "documents");
    Some(list)
}

/// How many documents are open (`Documents.Count` only, no document read).
pub(crate) fn document_total(backend: &ComBackend, label: &str) -> Option<usize> {
    let options = ListOptions { offset: 0, limit: 0, with_paths: false };
    let list = timed(label, || backend.documents(options))?;
    assert_released(backend, label);
    Some(list.total)
}

/// The position in `list` of the first document whose kind is one of `kinds` (a kind Solid
/// Edge did not answer never counts).
pub(crate) fn position_of(list: &DocumentList, kinds: &[DocumentKind]) -> Option<usize> {
    list.items.iter().position(|d| d.kind.is_some_and(|k| kinds.contains(&k)))
}

/// The document at `at` of `list` as the tools name it: its position with its listed name and
/// full path, which the backend checks on the object it reads.
pub(crate) fn listed_ref(list: &DocumentList, at: usize) -> DocumentRef {
    let doc = &list.items[at];
    DocumentRef::At {
        index: list.offset.saturating_add(at),
        name: doc.name.clone(),
        full_path: doc.full_path.clone(),
    }
}

/// Say that no document of `what` kind is open, so this part of the test was skipped.
pub(crate) fn skipped(what: &str) {
    println!("no {what} open: skipped");
}

/// What a one-document read answered, in words.
pub(crate) fn read_kind<T>(read: &DocumentRead<T>) -> String {
    match read {
        DocumentRead::Read { document, .. } => format!("read ({})", kind_label(document.kind)),
        DocumentRead::WrongKind { document } => {
            format!("wrong kind ({})", kind_label(document.kind))
        }
        DocumentRead::NoActiveDocument => "no active document".to_owned(),
    }
}

/// A `Type` number as reported: its word when the backend knows one, always with the number.
pub(crate) fn shown_type(number: Option<i64>) -> String {
    match number {
        None => "unknown".to_owned(),
        Some(n) => match type_word(n) {
            Some(word) => format!("{word} ({n})"),
            None => format!("raw {n}"),
        },
    }
}

/// Run a read that does not apply to its document and check the answer is the one the backend
/// defines for that: [`DocumentRead::WrongKind`], or an error of kind
/// [`ErrorKind::Unsupported`]. Prints the answer; `None` when Solid Edge is not running. Any
/// other answer fails the test without retrying.
pub(crate) fn expect_not_applicable<T>(
    label: &str,
    call: impl FnOnce() -> Result<DocumentRead<T>, BackendError>,
) -> Option<()> {
    let started = Instant::now();
    let result = call();
    let took = ms(started.elapsed());
    match result {
        Ok(DocumentRead::WrongKind { document }) => {
            let kind = kind_label(document.kind);
            println!("  {label}: {took:.1} ms, wrong kind ({kind}), as expected");
            Some(())
        }
        Ok(other) => panic!("{label}: expected the wrong-kind answer, got {}", read_kind(&other)),
        Err(e) if e.kind() == ErrorKind::Unsupported => {
            println!("  {label}: {took:.1} ms, error kind {:?}, as expected", e.kind());
            Some(())
        }
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("  {label}: Solid Edge not running; nothing else is read");
            None
        }
        Err(e) => panic!(
            "{label}: error kind {:?} after {took:.1} ms, not the wrong-kind answer; stopping \
             without retrying",
            e.kind()
        ),
    }
}
