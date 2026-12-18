// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_set` through the backend against the Solid Edge running on this machine,
//! if any, checked by the tool's own check on the real index of this machine (`SE_MCP_INDEX`,
//! else the per-user default).
//!
//! `cargo test -p solidedge-mcp --test live_set_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it did
//! not create: it creates one new part document, checks that the active document is that part
//! (by name), adds a variable with the variable tool's backend call, reaches the variable as an
//! object (`ActiveDocument`, `Variables`, `Item(name)` through the generic get and call), and
//! then:
//!
//! - writes the variable's `Value` to a new number and expects it took;
//! - writes a string into `Value` and expects the refusal, with the value read again unchanged;
//! - writes `Dirty` on the document and expects the deny rule's refusal.
//!
//! Then it gives every handle back and closes the part without saving. Each COM call times out
//! after 5 s; on any error the test stops at once without retrying (the part may then stay
//! open; close it without saving). When Solid Edge is not running, or there is no index, it
//! says so and passes. Texts of the index are not printed.

use std::path::Path;
use std::time::{Duration, Instant};

use se_index::db::Index;
use solidedge_mcp::backend::generic::{
    CallKind, CallPlan, GenericArg, GenericTarget, GenericValue, HandleText, ObjectType, Scalar,
    SetRequest,
};
use solidedge_mcp::backend::variable_set::{Change, ValueUnits, VariableSetSpec};
use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, ErrorKind, GenericOutcome, GenericRefusal,
    GenericRequest, ReleaseOutcome, ReleaseRequest,
};
use solidedge_mcp::live::generic::Checker;
use solidedge_mcp::live::generic::set::answer;
use solidedge_mcp::mode::Mode;
use solidedge_mcp::paths::{self, ProcessEnv};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The variable the test adds, its first value and the value it writes.
const VARIABLE: &str = "SpokeCount";
const FIRST_VALUE: f64 = 4.0;
const NEW_VALUE: f64 = 6.0;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The answer of one backend call; any error stops the test at once.
    pub(crate) fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> T {
        let started = Instant::now();
        let result = call();
        println!("{label}: {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
        result.unwrap_or_else(|e| {
            panic!("{label} failed ({:?}), stopping without retrying", e.kind())
        })
    }

    /// The value `member` of `target` answers, through the generic get or call with `args`;
    /// the index check is tested in `live_generic.rs`, so this one lets the call through.
    pub(crate) fn generic(
        backend: &ComBackend,
        (kind, target, member): (CallKind, GenericTarget, &str),
        args: Vec<GenericArg>,
    ) -> GenericValue {
        let asked = GenericRequest { kind, target, member: member.to_owned(), args };
        let check = |_: &ObjectType| Ok::<CallPlan, GenericRefusal>(CallPlan::default());
        let label = format!("{} {member}", kind.tool());
        match timed(&label, || backend.generic(&asked, &check)) {
            GenericOutcome::Answered(answer) => answer.value,
            GenericOutcome::Refused(refusal) => panic!("{label} was refused: {refusal}"),
        }
    }

    pub(crate) fn kept(value: &GenericValue) -> HandleText {
        match value {
            GenericValue::Object(o) => o.handle.clone(),
            other => panic!("not an object: {other:?}"),
        }
    }

    /// `se_set` of `member` on `target` to `value`, checked on the real index in full mode:
    /// the answer's text, or the text of its error result.
    pub(crate) fn set(
        backend: &ComBackend,
        index: &Path,
        (target, member, value): (&HandleText, &str, GenericArg),
    ) -> Result<String, String> {
        let target = GenericTarget::Handle(target.clone());
        let request = SetRequest { target, member: member.to_owned(), value, dry_run: false };
        let checker = Checker::for_set(Index::open(index).unwrap(), Mode::Full, &request);
        timed(&format!("se_set {member}"), || answer(backend, &checker, &request))
    }

    /// The variable's value, read through the generic get.
    pub(crate) fn value_of(backend: &ComBackend, variable: &HandleText) -> f64 {
        let step = (CallKind::Get, GenericTarget::Handle(variable.clone()), "Value");
        match generic(backend, step, Vec::new()) {
            GenericValue::Number(n) => n,
            other => panic!("not a number: {other:?}"),
        }
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge and the index; creates a new part, writes one variable's \
            value in it and closes it without saving"]
fn se_set_writes_a_variable_value_and_refuses_strings_and_dirty() {
    let (index, _) = paths::index_path(None, &ProcessEnv).unwrap();
    if !index.is_file() {
        println!("no index at the default path; nothing is created");
        return;
    }
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let app = (CallKind::Get, GenericTarget::Application, "ActiveDocument");
    let document = kept(&generic(&backend, app, Vec::new()));
    let name = (CallKind::Get, GenericTarget::Handle(document.clone()), "Name");
    let GenericValue::Text(active) = generic(&backend, name, Vec::new()) else {
        panic!("the active document has no name")
    };
    assert_eq!(Some(active.as_str()), part.name.as_deref(), "the active document is not the part");

    let first = Change::Value { value: FIRST_VALUE, units: ValueUnits::Scalar };
    let spec = VariableSetSpec::new(part.id, VARIABLE, first).unwrap();
    let added = timed("variable_set (add)", || backend.variable_set(&spec));
    assert!(added.outcome.is_ok(), "{:?}", added.outcome);
    let variables = (CallKind::Get, GenericTarget::Handle(document.clone()), "Variables");
    let variables = kept(&generic(&backend, variables, Vec::new()));
    let item = (CallKind::Call, GenericTarget::Handle(variables), "Item");
    let by_name = vec![GenericArg::Scalar(Scalar::Text(VARIABLE.to_owned()))];
    let variable = kept(&generic(&backend, item, by_name));
    assert!((value_of(&backend, &variable) - FIRST_VALUE).abs() < 1e-9);

    let number = GenericArg::Scalar(Scalar::Number(NEW_VALUE));
    let written = set(&backend, &index, (&variable, "Value", number));
    let text = written.unwrap_or_else(|e| panic!("the value did not take: {e}"));
    assert!(text.lines().next().is_some_and(|l| l.ends_with(": set.")), "{text}");
    assert!((value_of(&backend, &variable) - NEW_VALUE).abs() < 1e-9);

    let string = GenericArg::Scalar(Scalar::Text("8".to_owned()));
    let refused = set(&backend, &index, (&variable, "Value", string)).unwrap_err();
    assert!(refused.contains("takes a number; a string was given"), "{refused}");
    assert!((value_of(&backend, &variable) - NEW_VALUE).abs() < 1e-9, "nothing was sent");

    let dirty = GenericArg::Scalar(Scalar::Bool(true));
    let denied = set(&backend, &index, (&document, "Dirty", dirty)).unwrap_err();
    assert!(denied.starts_with("se_set never writes Dirty of "), "{denied}");

    let released = backend.generic_release(&ReleaseRequest::All).unwrap();
    assert!(matches!(released, ReleaseOutcome::Released { kept: 0, .. }), "{released:?}");
    let discard = CloseSpec { document: part.id, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = closed.unwrap_or_else(|refusal| panic!("close was refused: {refusal}"));
    assert!(closed.count_dropped(), "{closed:?}");
}
