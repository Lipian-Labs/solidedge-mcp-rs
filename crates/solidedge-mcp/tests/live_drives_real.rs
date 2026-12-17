// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_drives`' backend read against the Solid Edge running on this machine,
//! if any.
//!
//! `cargo test -p solidedge-mcp --test live_drives_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates or changes a document: it reads
//! the variable tables of the open documents (the active one first) with property gets and
//! the collections' `Item` and `Query` only (see `backend/com/drives.rs`), then builds the
//! graph and counts loops, links and warnings. It prints counts and timings only, never
//! names, paths or formulas. Each COM call times out after 5 s; on a timeout or a busy Solid
//! Edge the test stops at once without retrying. When Solid Edge is not running it says so
//! and passes. After the read the session must hold no object handle.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::drives::direction::{against, not_updated};
use solidedge_mcp::backend::drives::graph::{Graph, Node};
use solidedge_mcp::backend::drives::loops::{components, shortest_loop};
use solidedge_mcp::backend::drives::{DrivesOptions, TableState};
use solidedge_mcp::backend::{Backend, ComBackend, DocumentRef, ErrorKind};

const TIMEOUT: Duration = Duration::from_secs(5);

#[test]
#[ignore = "needs a running Solid Edge; reads properties only"]
fn drives_read_the_running_solid_edge_and_release_every_handle() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let started = Instant::now();
    let read = match backend.drives(&DocumentRef::Active, &DrivesOptions::default()) {
        Ok(read) => read,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("Solid Edge not running; nothing is read");
            return;
        }
        Err(e) => panic!(
            "drives failed after {} ms ({:?}), stopping without retrying",
            started.elapsed().as_millis(),
            e.kind()
        ),
    };
    println!(
        "drives: {:.1} ms; {} open, {} read, stopped {:?}, complete {}",
        started.elapsed().as_secs_f64() * 1000.0,
        read.open,
        read.documents.len(),
        read.stopped,
        read.is_complete()
    );
    println!(
        "  {} entries, {} calls, {:.1} ms in the backend",
        read.stats.entries,
        read.stats.calls,
        read.stats.elapsed.as_secs_f64() * 1000.0
    );
    for doc in &read.documents {
        println!(
            "  doc: kind {:?}, state {:?}, entries {}/{}, unreadable {}, cut {:?}, children {:?}",
            doc.kind.map(|k| k.label()),
            doc.state,
            doc.entries.len(),
            doc.total,
            doc.unreadable,
            doc.cut,
            doc.children.as_ref().map(|c| (c.files.len(), c.total))
        );
        let no_system = doc.entries.iter().filter(|e| e.system_name.is_none()).count();
        let no_name = doc.entries.iter().filter(|e| e.name.is_none()).count();
        if doc.state == TableState::Read {
            println!("    without a system name {no_system}, without a name {no_name}");
        }
    }
    assert_eq!(backend.live_handles().unwrap(), Some(0), "drives left handles behind");

    let built = Instant::now();
    let graph = Graph::build(&read);
    let loops = components(&graph);
    let lengths: Vec<usize> = loops.iter().map(|c| shortest_loop(&graph, c).len()).collect();
    let edges: usize = graph.uses.iter().map(Vec::len).sum();
    let outside = graph.nodes.iter().filter(|n| matches!(n, Node::Outside(_))).count();
    let stale = (0..graph.nodes.len()).filter(|&n| not_updated(&read, &graph, n)).count();
    println!(
        "graph: {:.1} ms; {} nodes ({outside} outside), {edges} edges, {} loops (lengths \
         {lengths:?}), {} against the usual direction, {stale} not updated",
        built.elapsed().as_secs_f64() * 1000.0,
        graph.nodes.len(),
        loops.len(),
        against(&read, &graph).len()
    );
}
