// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_occurrences` and `se_bom`'s backend reads against the Solid Edge running
//! on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_occurrences_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates or changes a document: it lists the
//! open documents (the reads of `se_documents`), then reads the first open assembly by its
//! place in that list. With no assembly open it reads the active document's occurrences and
//! bill of materials anyway, which must answer that the document is not an assembly after
//! reading only its `Name` and `Type`. Only property gets plus the collections' `Item` (see
//! `backend/occurrences.rs`). It prints counts, kinds, flags and timings; names and paths
//! only as lengths. Each COM call times out after 5 s; on a timeout or a busy Solid Edge the
//! test stops at once without retrying. When Solid Edge is not running it says so and passes.
//! After every backend call the session must hold no object handle.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    AssemblyRead, Backend, BackendError, BomLevels, BomOptions, ComBackend, DocumentRef, ErrorKind,
    ListOptions, OccurrenceOptions, ReadStats, is_assembly,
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
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                Some(value)
            }
            Err(e) if e.kind() == ErrorKind::NotRunning => {
                println!("{label}: Solid Edge not running; nothing else is read");
                None
            }
            Err(e) => panic!(
                "{label} failed after {} ms ({:?}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    pub(crate) fn cost(stats: &ReadStats) -> String {
        let ms = stats.elapsed.as_secs_f64() * 1000.0;
        let per = if stats.occurrences == 0 { 0.0 } else { ms / stats.occurrences as f64 };
        let per_call = if stats.calls == 0 { 0.0 } else { ms / stats.calls as f64 };
        format!(
            "{} occurrences, {} calls, {ms:.1} ms ({per:.2} ms per occurrence, {per_call:.3} ms \
             per call)",
            stats.occurrences, stats.calls
        )
    }

    pub(crate) fn length(text: Option<&String>) -> Option<usize> {
        text.map(|t| t.chars().count())
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; reads properties only"]
fn occurrences_and_bom_read_the_running_solid_edge_and_release_every_handle() {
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

    let Some(at) = list.items.iter().position(|d| d.kind.is_some_and(is_assembly)) else {
        println!("no assembly is open: the active document must be answered as not an assembly");
        let options = OccurrenceOptions {
            document: DocumentRef::Active,
            depth: 1,
            from: Vec::new(),
            max_occurrences: 10,
        };
        let started = Instant::now();
        let tree = backend.occurrences(&options);
        let Some(tree) = stop_on("occurrences of the active document", started.elapsed(), tree)
        else {
            return;
        };
        match &tree {
            AssemblyRead::NotAnAssembly { name, kind } => {
                println!(
                    "  not an assembly: {}, name length {:?}",
                    kind.label(),
                    length(name.as_ref())
                );
            }
            AssemblyRead::NoActiveDocument => println!("  no active document"),
            AssemblyRead::Read(_) => panic!("an assembly was read though none is listed"),
        }
        assert_eq!(backend.live_handles().unwrap(), Some(0), "occurrences left handles behind");
        let started = Instant::now();
        let bom = backend.bom(&BomOptions {
            document: DocumentRef::Active,
            levels: BomLevels::All,
            max_occurrences: 10,
        });
        let Some(bom) = stop_on("bom of the active document", started.elapsed(), bom) else {
            return;
        };
        assert!(!matches!(bom, AssemblyRead::Read(_)));
        assert_eq!(backend.live_handles().unwrap(), Some(0), "bom left handles behind");
        return;
    };

    let doc = &list.items[at];
    let document = DocumentRef::At {
        index: list.offset + at,
        name: doc.name.clone(),
        full_path: doc.full_path.clone(),
    };
    println!("assembly at position {at}, name length {:?}", length(doc.name.as_ref()));
    let started = Instant::now();
    let tree = backend.occurrences(&OccurrenceOptions {
        document: document.clone(),
        depth: 2,
        from: Vec::new(),
        max_occurrences: 200,
    });
    let Some(tree) = stop_on("occurrences, depth 2", started.elapsed(), tree) else { return };
    let AssemblyRead::Read(tree) = tree else { panic!("the listed assembly was not read") };
    println!("  top level {}, read: {}", tree.top_level, cost(&tree.stats));
    let count = |f: &dyn Fn(&solidedge_mcp::backend::OccurrenceInfo) -> bool| {
        tree.items.iter().filter(|i| f(i)).count()
    };
    println!(
        "  unreadable {}, assemblies {}, hidden {}, reference only {}, not in reports {}, \
         quantity not 1 {}, file unknown {}, cut {}",
        count(&|i| !i.read),
        count(&|i| i.assembly == Some(true)),
        count(&|i| i.visible == Some(false)),
        count(&|i| i.reference_only == Some(true)),
        count(&|i| i.in_reports == Some(false)),
        count(&|i| i.quantity.is_some_and(|q| q != 1)),
        count(&|i| i.read && i.file.is_none()),
        tree.next.is_some()
    );
    assert_eq!(backend.live_handles().unwrap(), Some(0), "occurrences left handles behind");

    let started = Instant::now();
    let bom = backend.bom(&BomOptions { document, levels: BomLevels::All, max_occurrences: 2000 });
    let Some(bom) = stop_on("bom, all levels", started.elapsed(), bom) else { return };
    let AssemblyRead::Read(bom) = bom else { panic!("the listed assembly was not read") };
    println!(
        "  rows {}, skipped {}, unreadable {}, unknown file {}, unknown quantity {}, complete {}, \
         read: {}",
        bom.rows.len(),
        bom.skipped,
        bom.unreadable,
        bom.unknown_file,
        bom.unknown_quantity,
        bom.complete,
        cost(&bom.stats)
    );
    assert_eq!(backend.live_handles().unwrap(), Some(0), "bom left handles behind");
}
