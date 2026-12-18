// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the backend of `se_get`, `se_call` and `se_release` against the Solid Edge
//! running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_generic_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates or changes a document: it reads the
//! application's `Name` and `Version`, then `Documents` (kept as a handle) and its `Count`,
//! and calls `Item(1)` on it only when a document is open; then it gives every kept handle
//! back. The member check passed to the backend lets everything through (the index check is
//! tested in `live_generic.rs`), and must see the live type of every target. It prints kinds,
//! counts and timings; texts and type names only as lengths. Each COM call times out after
//! 5 s; on a timeout or a busy Solid Edge the test stops at once without retrying. When Solid
//! Edge is not running it says so and passes. With nothing kept the session must hold no
//! object handle after every backend call, and exactly the kept ones otherwise.
//!
//! The by-reference part (`live_generic_real/byref.rs`) creates one new part document with a
//! block and reads outputs from its body and one of its edges; see there.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::generic::{
    CallKind, CallPlan, GenericArg, GenericTarget, GenericValue, HandleText, ObjectType, Scalar,
};
use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, ErrorKind, GenericOutcome, GenericRefusal, GenericRequest,
    ReleaseOutcome, ReleaseRequest,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The kind of a value, with lengths instead of texts.
    pub(crate) fn shown(value: &GenericValue) -> String {
        match value {
            GenericValue::Text(t) => format!("text of {} characters", t.chars().count()),
            GenericValue::Int(n) => format!("integer {n}"),
            GenericValue::Object(o) => format!(
                "object, type name length {:?}",
                o.object_type.as_ref().map(|t| t.name.chars().count())
            ),
            GenericValue::Array(items) => format!("array of {}", items.len()),
            other => format!("{other:?}"),
        }
    }

    /// Runs one get or call with a check that lets it through but must see a type; `None`
    /// when Solid Edge is not running.
    pub(crate) fn ask(
        backend: &ComBackend,
        request: &GenericRequest,
    ) -> Option<(ObjectType, GenericValue)> {
        let seen = std::sync::Mutex::new(None);
        let check = |t: &ObjectType| {
            *seen.lock().unwrap() = Some(t.clone());
            Ok::<CallPlan, GenericRefusal>(CallPlan::default())
        };
        let started = Instant::now();
        let outcome = backend.generic(request, &check);
        let label = format!("{} {}", request.kind.tool(), request.member);
        let outcome = stop_on(&label, started.elapsed(), outcome)?;
        let GenericOutcome::Answered(answer) = outcome else {
            panic!("{label} was refused: {outcome:?}")
        };
        let checked = seen.lock().unwrap().clone();
        assert_eq!(checked.as_ref(), Some(&answer.target_type), "{label}: the check saw the type");
        println!("  {}; {} kept", shown(&answer.value), answer.kept);
        Some((answer.target_type, answer.value))
    }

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

    pub(crate) fn request(kind: CallKind, target: GenericTarget, member: &str) -> GenericRequest {
        GenericRequest { kind, target, member: member.to_owned(), args: Vec::new() }
    }

    pub(crate) fn kept_handle(value: &GenericValue) -> HandleText {
        match value {
            GenericValue::Object(o) => o.handle.clone(),
            other => panic!("not an object: {other:?}"),
        }
    }
}

use support::*;

#[cfg(test)]
#[path = "live_generic_real/byref.rs"]
mod byref;

#[test]
#[ignore = "needs a running Solid Edge; reads properties only"]
fn generic_reads_keep_objects_and_release_every_handle() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let name = request(CallKind::Get, GenericTarget::Application, "Name");
    let Some((app, _)) = ask(&backend, &name) else { return };
    println!("  application type name length {}", app.name.chars().count());
    let version = request(CallKind::Get, GenericTarget::Application, "Version");
    ask(&backend, &version).unwrap();
    assert_eq!(backend.live_handles().unwrap(), Some(0), "plain reads left handles behind");

    let documents = request(CallKind::Get, GenericTarget::Application, "Documents");
    let (_, value) = ask(&backend, &documents).unwrap();
    let documents = kept_handle(&value);
    assert_eq!(backend.live_handles().unwrap(), Some(1), "Documents is kept");
    let count = request(CallKind::Get, GenericTarget::Handle(documents.clone()), "Count");
    let (_, count) = ask(&backend, &count).unwrap();
    if matches!(count, GenericValue::Int(n) if n > 0) {
        let mut item = request(CallKind::Call, GenericTarget::Handle(documents), "Item");
        item.args = vec![GenericArg::Scalar(Scalar::Int(1))];
        let (_, value) = ask(&backend, &item).unwrap();
        let document = kept_handle(&value);
        assert_eq!(backend.live_handles().unwrap(), Some(2), "the document is kept too");
        let one = ReleaseRequest::Handles(vec![document]);
        let released = backend.generic_release(&one).unwrap();
        assert_eq!(released, ReleaseOutcome::Released { released: 1, kept: 1 });
    } else {
        println!("  no document open; Item is not called");
    }
    let released = backend.generic_release(&ReleaseRequest::All).unwrap();
    assert_eq!(released, ReleaseOutcome::Released { released: 1, kept: 0 });
    assert_eq!(backend.live_handles().unwrap(), Some(0), "release left handles behind");
}
