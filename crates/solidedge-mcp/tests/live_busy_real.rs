// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data tests: the running Solid Edge, if any, while it is busy or holds a modal dialog,
//! and while a document is closed during the reads (issue 50, the last two boxes; issue 39).
//!
//! Run them one at a time, each with its own filter (with a dialog open the second would fail):
//!
//! `cargo test -p solidedge-mcp --test live_busy_real status_and -- --ignored --nocapture`
//! `cargo test -p solidedge-mcp --test live_busy_real a_document_closed -- --ignored --nocapture`
//!
//! Neither test starts Solid Edge or opens, activates, saves, closes or changes a document:
//! they only read (application and document property gets, the documents collection's `Item`,
//! a document's `Properties.Count`); the dialog probe only asks the window manager.
//!
//! `status_and_dialog_probe_answer_whatever_state_solid_edge_is_in`: reads the status, probes
//! the dialog state, makes one cheap read (the document count) and probes again. It prints the
//! error kind of an unanswered call, the dialog state's kind and, for a modal dialog, only the
//! lengths of its title and class. It passes in any state: run it once with Solid Edge idle and
//! once with a modal dialog open (or Solid Edge busy). Each COM call times out after 3 s; on a
//! timeout or a busy Solid Edge it probes the dialog once and stops at once without retrying.
//! Any other error than busy or timeout fails it.
//!
//! `a_document_closed_during_the_reads_is_not_a_lost_connection`: for about 20 s it lists the
//! documents and reads each one's property-set count by its place in the list, over and over,
//! printing every change of the document count and the kind of every error. Close a document
//! by hand while it runs (one with no unsaved changes, so Solid Edge asks nothing). Every
//! error must be "not found" (the document changed, or its object went away), never a lost
//! connection, and the next read must succeed. With nothing closed it passes after the loop.
//! Each COM call times out after 5 s; any other error stops it at once without retrying.
//!
//! When Solid Edge is not running both say so and pass. After every call that was answered
//! (and after every "not found") the session must hold no object handle.

#[path = "common/live_reads.rs"]
mod reads;

use std::thread;
use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DialogInfo, DocumentList, ErrorKind, ListOptions, Page,
};

use reads::*;

/// The timeout of each COM call of the busy test.
const BUSY_TIMEOUT: Duration = Duration::from_secs(3);
/// The timeout of each COM call of the closing test.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the closing test reads.
const LOOP_FOR: Duration = Duration::from_secs(20);
/// The pause between two rounds of the closing test.
const PAUSE: Duration = Duration::from_millis(100);
/// The property-set window each document read takes: the count, one set.
const PAGE: Page = Page { offset: 0, limit: 1 };
/// The document count alone.
const COUNT_ONLY: ListOptions = ListOptions { offset: 0, limit: 0, with_paths: false };

/// How one call of the busy test was answered.
enum Answer<T> {
    /// Answered.
    Value(T),
    /// Busy or timed out: stop without retrying.
    Unresponsive,
    /// Solid Edge is not running.
    NotRunning,
}

/// Helpers of the busy test, in a `cfg(test)` module so the workspace's test-only lint
/// allowances apply.
#[cfg(test)]
mod busy {
    use super::*;

    /// The dialog state's kind; for a modal dialog only the lengths of its title and class.
    pub(crate) fn dialog_shown(dialog: &DialogInfo) -> String {
        match dialog {
            DialogInfo::None => "none".to_owned(),
            DialogInfo::Modal { title, title_cut, class } => format!(
                "modal (title length {}, cut {title_cut}, class length {})",
                title.chars().count(),
                class.chars().count()
            ),
            DialogInfo::Disabled => "disabled, no dialog found".to_owned(),
            DialogInfo::Hung => "hung".to_owned(),
            DialogInfo::Unknown { reason } => format!("unknown ({reason})"),
        }
    }

    /// Run one call; busy and timeout are answers here, any other error but "not running"
    /// fails the test.
    pub(crate) fn answer<T>(
        label: &str,
        call: impl FnOnce() -> Result<T, BackendError>,
    ) -> Answer<T> {
        let started = Instant::now();
        let result = call();
        let took = ms(started.elapsed());
        match result {
            Ok(value) => {
                println!("{label}: answered in {took:.1} ms");
                Answer::Value(value)
            }
            Err(e) if e.is_unresponsive() => {
                println!("{label}: error kind {:?} after {took:.1} ms; not retried", e.kind());
                Answer::Unresponsive
            }
            Err(e) if e.kind() == ErrorKind::NotRunning => {
                println!("{label}: Solid Edge not running; nothing else is read");
                Answer::NotRunning
            }
            Err(e) => panic!(
                "{label}: error kind {:?} after {took:.1} ms; only an answer, busy or timeout \
                 is expected",
                e.kind()
            ),
        }
    }

    /// Probe the dialog state, which must answer at once.
    pub(crate) fn probe(backend: &ComBackend, when: &str) {
        let started = Instant::now();
        let dialog = backend.dialog();
        let took = started.elapsed();
        println!("dialog probe {when}: {} ({:.1} ms)", dialog_shown(&dialog), ms(took));
        assert!(took < BUSY_TIMEOUT, "the dialog probe waited {} ms", took.as_millis());
    }
}

#[test]
#[ignore = "needs a running Solid Edge, idle or with a modal dialog open; reads only"]
fn status_and_dialog_probe_answer_whatever_state_solid_edge_is_in() {
    let backend = ComBackend::solid_edge(BUSY_TIMEOUT);
    let status = match busy::answer("status", || backend.status()) {
        Answer::Value(status) => status,
        Answer::Unresponsive => {
            busy::probe(&backend, "after the unanswered status");
            return;
        }
        Answer::NotRunning => return,
    };
    println!(
        "  documents open {:?}, dialog as the status saw it: {}",
        status.document_count,
        busy::dialog_shown(&status.dialog)
    );
    assert_released(&backend, "status");
    busy::probe(&backend, "after the status");
    match busy::answer("document count", || backend.documents(COUNT_ONLY)) {
        Answer::Value(list) => {
            println!("  documents open: {}", list.total);
            assert_released(&backend, "the document count");
            busy::probe(&backend, "after the document count");
        }
        Answer::Unresponsive => busy::probe(&backend, "after the unanswered document count"),
        Answer::NotRunning => {}
    }
}

/// What the closing test has seen so far.
struct Watch {
    started: Instant,
    rounds: usize,
    total: usize,
    errors: usize,
    /// An error was answered: the next read must succeed.
    after_error: bool,
}

/// Helpers of the closing test, in a `cfg(test)` module so the workspace's test-only lint
/// allowances apply.
#[cfg(test)]
mod closing {
    use super::*;

    /// What a "not found" says happened, from its sentence (which names no document).
    fn cause(e: &BackendError) -> &'static str {
        let text = e.to_string();
        if text.contains("went away") {
            "an object went away"
        } else if text.contains("changed while reading") {
            "the documents changed"
        } else {
            "another not found"
        }
    }

    /// One read of the loop: the value, or `None` after a "not found" (printed, counted). Any
    /// other error fails the test, as does any error right after one.
    pub(crate) fn read<T>(
        backend: &ComBackend,
        watch: &mut Watch,
        label: &str,
        call: impl FnOnce() -> Result<T, BackendError>,
    ) -> Option<T> {
        let result = call();
        let at = watch.started.elapsed().as_secs_f64();
        match result {
            Ok(value) => {
                assert_released(backend, label);
                watch.after_error = false;
                Some(value)
            }
            Err(e) if e.kind() == ErrorKind::NotFound && !watch.after_error => {
                let (round, kind) = (watch.rounds, e.kind());
                println!("  round {round} at {at:.2} s: {label}: {kind:?}, {}", cause(&e));
                assert_released(backend, label);
                watch.errors = watch.errors.saturating_add(1);
                watch.after_error = true;
                None
            }
            Err(e) => panic!(
                "round {} at {at:.2} s: {label}: error kind {:?} (right after an error: {}); \
                 stopping without retrying",
                watch.rounds,
                e.kind(),
                watch.after_error
            ),
        }
    }

    /// One round: list the documents, then read each one's property-set count.
    pub(crate) fn round(backend: &ComBackend, watch: &mut Watch) {
        watch.rounds = watch.rounds.saturating_add(1);
        let options = ListOptions { offset: 0, limit: LIST_LIMIT, with_paths: true };
        let Some(list) = read(backend, watch, "documents", || backend.documents(options)) else {
            return;
        };
        if list.total != watch.total {
            let at = watch.started.elapsed().as_secs_f64();
            println!(
                "  round {} at {at:.2} s: document count {} -> {} (unreadable {})",
                watch.rounds, watch.total, list.total, list.unreadable
            );
            watch.total = list.total;
        }
        each_document(backend, watch, &list);
    }

    /// Read each listed document's property-set count; stop the round at a "not found".
    fn each_document(backend: &ComBackend, watch: &mut Watch, list: &DocumentList) {
        for at in 0..list.items.len() {
            let target = listed_ref(list, at);
            let call = || backend.property_sets(&target, PAGE);
            if read(backend, watch, "property sets", call).is_none() {
                return;
            }
        }
    }
}

#[test]
#[ignore = "needs a running Solid Edge; close a saved, unmodified document by hand while it runs"]
fn a_document_closed_during_the_reads_is_not_a_lost_connection() {
    let backend = ComBackend::solid_edge(CLOSE_TIMEOUT);
    let Some(total) = document_total(&backend, "document count") else { return };
    println!("  {total} open; reading for {} s: close a document now", LOOP_FOR.as_secs());
    let mut watch =
        Watch { started: Instant::now(), rounds: 0, total, errors: 0, after_error: false };
    while watch.started.elapsed() < LOOP_FOR {
        closing::round(&backend, &mut watch);
        thread::sleep(PAUSE);
    }
    if watch.after_error {
        let label = "the read after the last error";
        let read = closing::read(&backend, &mut watch, label, || backend.documents(COUNT_ONLY));
        assert!(read.is_some(), "{label} did not succeed");
    }
    println!(
        "  {} rounds, {} \"not found\" answers, documents open at the end {}",
        watch.rounds, watch.errors, watch.total
    );
}
