// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the COM backend of the live tools against the Solid Edge running on this
//! machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and only reads: property gets of the application (`Name`,
//! `Version`, `Visible`, `ActiveDocument`, `Documents`, and `hWnd`, which `se-com` reads once at
//! attach for its dialog probe), of the documents collection (`Count`, and `Item(index)`, read
//! as a property and only called as a method when that is refused) and of each document
//! (`Name`, `FullName`, `Path`, `Type`, `Dirty`, `ReadOnly`). No put, no other method; the
//! dialog probe only asks the window manager. It prints whether it attached, the application's
//! name and version, the document count, the dialog state (for a dialog only the lengths of its
//! title and class), and per document its type and flags with the LENGTH of its name and path,
//! never the name or path. Each COM call times out after 5 s; on a timeout or a busy Solid Edge
//! the test stops at once without retrying. When Solid Edge is not running it says so and
//! passes. After every backend call the session must hold no object handle.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    ActiveDocument, Backend, BackendError, ComBackend, DialogInfo, DocumentInfo, ErrorKind,
    ListOptions,
};

const TIMEOUT: Duration = Duration::from_secs(5);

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
                println!("{label}: {} ms", took.as_secs_f64() * 1000.0);
                Some(value)
            }
            Err(e) if e.kind() == ErrorKind::NotRunning => {
                println!("{label}: Solid Edge not running ({e}); nothing else is read");
                None
            }
            Err(e) => panic!(
                "{label} failed after {} ms, stopping without retrying: {e}",
                took.as_millis()
            ),
        }
    }

    pub(crate) fn flags(doc: &DocumentInfo) -> String {
        format!(
            "type {:?}, active {:?}, modified {:?}, read-only {:?}, name length {:?}, path length {:?}",
            doc.kind.map(|k| k.label()),
            doc.active,
            doc.modified,
            doc.read_only,
            doc.name.as_ref().map(|n| n.chars().count()),
            doc.full_path.as_ref().map(|p| p.chars().count()),
        )
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; reads properties only"]
fn the_backend_reads_the_running_solid_edge_and_releases_every_handle() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    assert_eq!(backend.live_handles().unwrap(), None, "nothing starts before the first call");

    let started = Instant::now();
    let status = backend.status();
    let Some(status) = stop_on("status", started.elapsed(), status) else { return };
    println!("  attached: yes");
    println!("  application: {:?}, version {:?}", status.name, status.version);
    println!("  visible: {:?}", status.visible);
    println!("  documents open: {:?}", status.document_count);
    // Only the kind of dialog state, never a dialog's title (it may name a document).
    let dialog = match &status.dialog {
        DialogInfo::Modal { title, class, .. } => {
            format!("modal (title length {}, class length {})", title.chars().count(), class.len())
        }
        other => format!("{other:?}"),
    };
    println!("  dialog: {dialog}");
    match &status.active {
        ActiveDocument::Some { name, kind } => println!(
            "  active document: type {:?}, name length {:?}",
            kind.map(|k| k.label()),
            name.as_ref().map(|n| n.chars().count())
        ),
        other => println!("  active document: {other:?}"),
    }
    assert_eq!(backend.live_handles().unwrap(), Some(0), "status left handles behind");

    let started = Instant::now();
    let list = backend.documents(ListOptions { offset: 0, limit: 50, with_paths: true });
    let Some(list) = stop_on("documents", started.elapsed(), list) else { return };
    println!(
        "  total {}, read {}, unreadable {}, complete {}",
        list.total,
        list.items.len(),
        list.unreadable,
        list.is_complete()
    );
    for (i, doc) in list.items.iter().enumerate() {
        println!("  document {}: {}", i.saturating_add(1), flags(doc));
    }
    println!("  Documents.Item answered as: {:?}", backend.item_access());
    assert_eq!(backend.live_handles().unwrap(), Some(0), "documents left handles behind");

    let started = Instant::now();
    let active = backend.active_document();
    let Some(active) = stop_on("active document", started.elapsed(), active) else { return };
    match &active {
        Some(doc) => println!("  active: {}", flags(doc)),
        None => println!("  active: none"),
    }
    assert_eq!(backend.live_handles().unwrap(), Some(0), "active_document left handles behind");
    if let Some(count) = status.document_count {
        assert_eq!(list.total, count);
    }
}
