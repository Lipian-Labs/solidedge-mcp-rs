// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the document backend calls (`se_open`, `se_save`, `se_close`) against the
//! Solid Edge running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_documents_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create, and copies nothing from elsewhere: it creates one new part
//! document, saves it as a new file in a scratch folder of its own, adds a variable and saves
//! it again, closes it, and opens that file again (twice: the second answer must be the same
//! id). Then it checks the refusals: a missing file, a new file that exists already, and a
//! close of a changed document without `discard`. It closes the document with `discard` at
//! the end, and the scratch folder is removed. Each COM call times out after 30 s; on any
//! error the test stops at once without retrying (a document it opened may then stay open;
//! close it without saving). When Solid Edge is not running it says so and passes.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::lifecycle::{check_open_path, check_save_as_path};
use solidedge_mcp::backend::variable_set::Change;
use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, DocId, DocumentKind, DocumentRefusal, ErrorKind,
    Outcome, SaveSpec, VariableSetSpec,
};

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

const TIMEOUT: Duration = Duration::from_secs(30);

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The answer of one backend call; any error stops the test at once.
    pub(crate) fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> T {
        let started = Instant::now();
        let result = call();
        let took = started.elapsed();
        match result {
            Ok(value) => {
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                value
            }
            Err(e) => panic!(
                "{label} failed after {} ms ({:?}: {e}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    /// The done answer of a document call; a refusal stops the test.
    pub(crate) fn done<T>(label: &str, outcome: Outcome<T>) -> T {
        outcome.unwrap_or_else(|refusal| panic!("{label} was refused: {refusal}"))
    }

    /// Add or change the variable `Width` of `doc`, which leaves the document changed.
    pub(crate) fn change(backend: &ComBackend, doc: DocId, formula: &str) {
        let spec = VariableSetSpec::new(doc, "Width", Change::Formula(formula.to_owned()));
        let spec = spec.unwrap();
        let set = timed(&format!("variable_set (Width = {formula})"), || {
            backend.variable_set(&spec)
        });
        assert!(set.outcome.is_ok(), "{:?}", set.outcome);
    }

    /// Save `doc` to its own file, and check every re-read.
    pub(crate) fn save_own(backend: &ComBackend, doc: DocId) {
        let spec = SaveSpec { document: doc, target: None };
        let saved = done("save", timed("save", || backend.document_save(&spec)));
        println!("  {saved:?}");
        assert!(saved.verified(), "{saved:?}");
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates a new part, saves it in a scratch folder, \
            closes it, opens it again and closes it"]
fn a_new_part_is_saved_as_a_file_closed_opened_again_and_closed_with_its_refusals() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let scratch = scratch::Scratch::new("documents-real");
    let folder = scratch.path().to_str().unwrap().to_owned();
    let file = check_save_as_path(&format!("{folder}\\block.par"), DocumentKind::Part).unwrap();

    // Never saved: a save to its own file is refused; save as the new file.
    let own = SaveSpec { document: part.id, target: None };
    let refused = timed("save (never saved)", || backend.document_save(&own));
    assert_eq!(refused, Err(DocumentRefusal::NeverSaved));
    let spec = SaveSpec { document: part.id, target: Some(file.clone()) };
    let saved = done("save as", timed("save as", || backend.document_save(&spec)));
    println!("  {saved:?}");
    assert!(saved.saved_as && saved.verified(), "{saved:?}");

    // A change, saved to its own file now, then closed.
    change(&backend, part.id, "20 mm");
    save_own(&backend, part.id);
    let close = CloseSpec { document: part.id, discard: false };
    let closed = done("close", timed("close", || backend.document_close(&close)));
    println!("  {closed:?}");
    assert!(closed.count_dropped() && closed.had_changes == Some(false), "{closed:?}");
    assert!(!backend.modeling_registry().has_document(part.id));

    // Opened again, and once more: the same id, nothing opened twice.
    let spec = check_open_path(&file).unwrap();
    let opened = done("open", timed("open", || backend.document_open(&spec)));
    println!("  {opened:?}");
    let described = (opened.kind, opened.read_only, opened.already);
    assert_eq!(described, (DocumentKind::Part, Some(false), false));
    let again = done("open again", timed("open again", || backend.document_open(&spec)));
    assert_eq!((again.id, again.already), (opened.id, true));

    // The refusals: a missing file, a new file that exists, a close with changes.
    let missing = check_open_path(&format!("{folder}\\missing.par")).unwrap_err();
    assert!(missing.contains("does not exist"), "{missing}");
    let taken = check_save_as_path(&file, DocumentKind::Part).unwrap_err();
    assert!(taken.contains("exists already"), "{taken}");
    let onto = SaveSpec { document: opened.id, target: Some(file.clone()) };
    let refused = timed("save as onto the file", || backend.document_save(&onto));
    assert!(matches!(refused, Err(DocumentRefusal::TargetTaken(_))), "{refused:?}");
    change(&backend, opened.id, "25 mm");
    let keep = CloseSpec { document: opened.id, discard: false };
    let refused = timed("close (changed)", || backend.document_close(&keep));
    assert_eq!(refused, Err(DocumentRefusal::Unsaved { known: true }));

    let discard = CloseSpec { document: opened.id, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = done("close (discard)", closed);
    println!("  {closed:?}");
    assert!(closed.count_dropped() && closed.had_changes == Some(true), "{closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
