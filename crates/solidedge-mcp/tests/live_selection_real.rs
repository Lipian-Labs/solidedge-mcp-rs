// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_selection` and `se_features`' backend reads against the Solid Edge
//! running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_selection_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates or changes a document, and never
//! changes the selection: it lists the open documents (the reads of `se_documents`), reads
//! the active document's selection (a selection set's `Count` and `Item`, then each object's
//! `Type` and `Name`), then the feature list of the first open part or sheet metal document by
//! its place in that list (`DesignEdgebarFeatures`, its `Count` and `Item`, then each
//! feature's `Name`, `Type`, `Status`, `Suppress` and `ModelingModeType`). With no part or
//! sheet metal document open it reads the active document's feature list anyway, which must
//! answer that the document is the wrong kind after reading only its `Name` and `Type`; with
//! no document open both reads must answer that none is active. It prints counts, type
//! numbers (with their word when the backend knows one), flags and timings; names only as
//! lengths. For the selection box of issue 50, select a face, an edge or an occurrence in the
//! active document before running it; with nothing selected it says so. Each COM call times
//! out after 5 s; on a timeout or a busy Solid Edge the test stops at once without retrying.
//! When Solid Edge is not running it says so and passes. After every backend call the session
//! must hold no object handle.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocumentRead, DocumentRef, ErrorKind, ListOptions, Page,
    reads_features, type_word,
};

const TIMEOUT: Duration = Duration::from_secs(5);
const PAGE: Page = Page { offset: 0, limit: 50 };

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// Stop on anything that is not an answer, saying why.
    pub(crate) fn stop_on<T>(
        label: &str,
        took: Duration,
        result: Result<T, BackendError>,
    ) -> Option<T> {
        match result {
            Ok(value) => {
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                Some(value)
            }
            Err(e) if e.kind() == ErrorKind::NotRunning => {
                println!("{label}: Solid Edge not running; nothing else is read");
                None
            }
            Err(e) if e.kind() == ErrorKind::Unsupported => {
                println!("{label}: unsupported ({e})");
                None
            }
            Err(e) => panic!(
                "{label} failed after {} ms ({:?}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    pub(crate) fn kind_of<T>(read: &DocumentRead<T>) -> String {
        match read {
            DocumentRead::Read { document, .. } => {
                format!("read {:?}", document.kind.map(|k| k.label()))
            }
            DocumentRead::WrongKind { document } => {
                format!("wrong kind {:?}", document.kind.map(|k| k.label()))
            }
            DocumentRead::NoActiveDocument => "no active document".to_owned(),
        }
    }

    pub(crate) fn shown_type(number: Option<i64>) -> String {
        match number {
            None => "unknown".to_owned(),
            Some(n) => type_word(n).map_or_else(|| format!("raw {n}"), |w| format!("{w} ({n})")),
        }
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; reads properties only"]
fn selection_and_features_read_the_running_solid_edge_and_release_every_handle() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let started = Instant::now();
    let list = backend.documents(ListOptions { offset: 0, limit: 50, with_paths: true });
    let Some(list) = stop_on("documents", started.elapsed(), list) else { return };
    let kinds: Vec<String> = list
        .items
        .iter()
        .map(|d| d.kind.map_or_else(|| "unknown".to_owned(), |k| k.label()))
        .collect();
    println!("  {} open: {kinds:?}", list.total);
    assert_eq!(backend.live_handles().unwrap(), Some(0));

    let started = Instant::now();
    let selection = backend.selection(&DocumentRef::Active, PAGE);
    if let Some(selection) =
        stop_on("selection of the active document", started.elapsed(), selection)
    {
        println!("  {}", kind_of(&selection));
        if list.total == 0 {
            assert_eq!(selection, DocumentRead::NoActiveDocument);
        }
        if let DocumentRead::Read { data, .. } = &selection {
            println!("  {} selected, {} unreadable", data.total, data.unreadable);
            if data.total == 0 {
                println!("  nothing selected: select a face, an edge or an occurrence, run again");
            }
            for item in &data.items {
                println!(
                    "  - {} type {}, name length {:?}",
                    item.position,
                    shown_type(item.type_number),
                    item.name.as_ref().map(|n| n.chars)
                );
            }
        }
    }
    assert_eq!(backend.live_handles().unwrap(), Some(0), "selection left handles behind");

    let target = match list.items.iter().position(|d| d.kind.is_some() && reads_features(d.kind)) {
        Some(at) => {
            let doc = &list.items[at];
            println!("features: part or sheet metal at position {at}");
            DocumentRef::At {
                index: list.offset + at,
                name: doc.name.clone(),
                full_path: doc.full_path.clone(),
            }
        }
        None => {
            println!("features: no part or sheet metal open; the active document is asked");
            DocumentRef::Active
        }
    };
    let started = Instant::now();
    let features = backend.features(&target, PAGE);
    if let Some(features) = stop_on("features", started.elapsed(), features) {
        println!("  {}", kind_of(&features));
        if target == DocumentRef::Active {
            assert!(!matches!(features, DocumentRead::Read { .. }), "no part is listed");
        }
        if let DocumentRead::Read { data, .. } = &features {
            println!("  {} features, {} unreadable", data.total, data.unreadable);
            for f in &data.items {
                println!(
                    "  - {} type {}, status {:?}, suppressed {:?}, mode {:?}, name length {:?}",
                    f.position,
                    shown_type(f.type_number),
                    f.status,
                    f.suppressed,
                    f.mode,
                    f.name.as_ref().map(|n| n.chars)
                );
            }
        }
    }
    assert_eq!(backend.live_handles().unwrap(), Some(0), "features left handles behind");
}
