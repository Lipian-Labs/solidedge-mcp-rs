// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: saved documents of the running Solid Edge, if any (issue 50, the saved
//! document box): selection by full path, the modified and read-only flags, and the document
//! identity check on saved paths.
//!
//! `cargo test -p solidedge-mcp --test live_saved_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates, saves, closes or changes a document.
//! It lists the open documents; for each that has a full path it prints its kind, modified
//! and read-only flags and the LENGTHS of its name and path, then:
//!
//! - resolves the full path the way the tools resolve a `document` argument
//!   (`live::properties::resolve`, which lists the documents again) and asserts it names the
//!   document at the same place in the list, with the same identity;
//! - reads the document's property sets through that reference (the identity check on the
//!   object read: `Documents.Item`, then `Name`, `FullName`, `Path`, `Type`, then
//!   `Properties.Count`);
//! - asks the identity check with the path in other letter case and `/` for `\` (must still
//!   read: paths compare as Windows compares file names), with a path that is not the
//!   document's, with the document claimed never saved, and with the document's identity at
//!   another document's place (all three must answer "not found", never read another
//!   document).
//!
//! Each COM call times out after 5 s; on a timeout or a busy Solid Edge the test stops at once
//! without retrying. When Solid Edge is not running, or no saved document is open, it says so
//! and passes. After every backend call the session must hold no object handle.

#[path = "common/live_reads.rs"]
mod reads;

use std::time::Duration;

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocumentList, DocumentRead, DocumentRef, ErrorKind, Page,
    PropertySetList,
};
use solidedge_mcp::live::properties::resolve;

use reads::*;

const TIMEOUT: Duration = Duration::from_secs(5);
/// The property-set window each identity probe reads: the count, one set.
const PAGE: Page = Page { offset: 0, limit: 1 };
/// Appended to a full path to make one that names no open document.
const NOT_THE_PATH: &str = ".absent";

/// What an identity probe answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// The document was read: its number of property sets.
    Read(usize),
    /// The document was read as one whose property sets are not read.
    WrongKind,
    /// Refused with this error kind (not found, unsupported).
    Refused(ErrorKind),
}

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// `path` with each character upper-cased on its own (when that gives one character) and
    /// every `\` as `/`.
    pub(crate) fn shouted(path: &str) -> String {
        path.chars()
            .map(|c| {
                if c == '\\' {
                    return '/';
                }
                let mut upper = c.to_uppercase();
                match (upper.next(), upper.next()) {
                    (Some(u), None) => u,
                    _ => c,
                }
            })
            .collect()
    }

    /// The answer of an identity probe, or the error that stops the test.
    fn probe_answer(
        result: Result<DocumentRead<PropertySetList>, BackendError>,
    ) -> Result<Probe, BackendError> {
        match result {
            Ok(DocumentRead::Read { data, .. }) => Ok(Probe::Read(data.total)),
            Ok(DocumentRead::WrongKind { .. }) => Ok(Probe::WrongKind),
            Ok(DocumentRead::NoActiveDocument) => panic!("a listed document read as no document"),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::Unsupported) => {
                Ok(Probe::Refused(e.kind()))
            }
            Err(e) => Err(e),
        }
    }

    /// Read the property sets of `target`; `None` when Solid Edge is not running.
    pub(crate) fn probe(backend: &ComBackend, label: &str, target: &DocumentRef) -> Option<Probe> {
        let answer = timed(label, || probe_answer(backend.property_sets(target, PAGE)))?;
        println!("    {label}: {answer:?}");
        assert_released(backend, label);
        Some(answer)
    }

    /// `listed` with another full path.
    pub(crate) fn with_path(listed: &DocumentRef, path: String) -> DocumentRef {
        match listed {
            DocumentRef::At { index, name, .. } => {
                DocumentRef::At { index: *index, name: name.clone(), full_path: Some(path) }
            }
            DocumentRef::Active => DocumentRef::Active,
        }
    }

    /// `listed` at another position.
    pub(crate) fn at_index(listed: &DocumentRef, other: usize) -> DocumentRef {
        match listed {
            DocumentRef::At { name, full_path, .. } => {
                DocumentRef::At { index: other, name: name.clone(), full_path: full_path.clone() }
            }
            DocumentRef::Active => DocumentRef::Active,
        }
    }

    /// Resolve `path` as the tools do; assert it names `listed`.
    pub(crate) fn resolved(backend: &ComBackend, path: &str, listed: &DocumentRef) -> Option<()> {
        let chosen = timed("    resolve by full path", || resolve(backend, Some(path)))?;
        assert_released(backend, "resolve");
        let chosen = match chosen {
            Ok(chosen) => chosen,
            Err(text) => panic!("the full path was not resolved ({} chars of error)", text.len()),
        };
        // Never print the references: they hold the name and path.
        assert!(chosen == *listed, "the full path resolved to another place or identity");
        println!("    resolved to the same place and identity as listed");
        Some(())
    }

    /// Check one saved document, the one at `at` of `list`.
    pub(crate) fn check_saved(backend: &ComBackend, list: &DocumentList, at: usize) -> Option<()> {
        let doc = &list.items[at];
        let path = doc.full_path.clone().unwrap_or_default();
        println!(
            "  document at position {at}: {}, modified {:?}, read-only {:?}, name length {:?}, \
             path length {}",
            kind_label(doc.kind),
            doc.modified,
            doc.read_only,
            chars(doc.name.as_deref()),
            path.chars().count()
        );
        let listed = listed_ref(list, at);
        resolved(backend, &path, &listed)?;
        let read = probe(backend, "read through the resolved reference", &listed)?;
        assert!(!matches!(read, Probe::Refused(_)), "the listed document was refused");
        let cased = probe(backend, "other case and slashes", &with_path(&listed, shouted(&path)))?;
        assert_eq!(cased, read, "the same path in other case is the same document");
        let wrong = with_path(&listed, format!("{path}{NOT_THE_PATH}"));
        let absent = probe(backend, "a path that is not the document's", &wrong)?;
        assert_eq!(absent, Probe::Refused(ErrorKind::NotFound));
        let unsaved = probe(backend, "claimed never saved", &with_path(&listed, String::new()))?;
        assert_eq!(unsaved, Probe::Refused(ErrorKind::NotFound));
        if let Some(other) = (0..list.items.len()).find(|i| *i != at) {
            let target = at_index(&listed, list.offset.saturating_add(other));
            let moved = probe(backend, "its identity at another document's place", &target)?;
            assert_eq!(moved, Probe::Refused(ErrorKind::NotFound));
        }
        Some(())
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge with a saved document open; reads properties only"]
fn saved_documents_are_found_by_full_path_and_checked_by_identity() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(list) = list_documents(&backend) else { return };
    let saved: Vec<usize> = (0..list.items.len())
        .filter(|i| list.items[*i].full_path.as_deref().is_some_and(|p| !p.is_empty()))
        .collect();
    let unsaved = list.items.len().saturating_sub(saved.len());
    println!("  saved {}, never saved or path unknown {unsaved}", saved.len());
    if saved.is_empty() {
        skipped("saved document");
        return;
    }
    for at in saved {
        if check_saved(&backend, &list, at).is_none() {
            return;
        }
    }
}
