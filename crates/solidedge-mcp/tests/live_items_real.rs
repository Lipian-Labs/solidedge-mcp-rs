// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the backend of `se_items` against the Solid Edge running on this machine, if
//! any.
//!
//! `cargo test -p solidedge-mcp --test live_items_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it did
//! not create, beyond listing the open documents' names: it creates one new part document,
//! keeps the application's `Documents` with the generic get and lists it (at least one item
//! with a `Name`), checks that the active document is the new part (by name), keeps its
//! `RefPlanes` and lists them (three items). The check passed to the backend lets everything
//! through and says `Item` is a method (the index check is tested in `live_items.rs`). Listed
//! items are not kept, so after the listings the session holds the part and the three objects
//! the test kept itself, and nothing more. Then it gives every kept handle back and closes the
//! part without saving. It prints counts and timings; names only as lengths. Each COM call
//! times out after 5 s; on any error the test stops at once without retrying (the part may then
//! stay open; close it without saving). When Solid Edge is not running it says so and passes.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::generic::items::{
    Cell, CollectionMembers, DEFAULT_PROPERTY, ItemEntry, ItemsCheck, ItemsListing, ItemsOutcome,
    ItemsRefusal, ItemsSpec, ListedItem, PropertyCheck,
};
use solidedge_mcp::backend::generic::{
    CallKind, CallPlan, GenericTarget, GenericValue, HandleText, ObjectType,
};
use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, ErrorKind, GenericOutcome, GenericRefusal,
    GenericRequest, ReleaseOutcome, ReleaseRequest,
};

const TIMEOUT: Duration = Duration::from_secs(5);
/// How many base reference planes a new part has.
const BASE_PLANES: usize = 3;
/// How many objects the test keeps itself: `Documents`, the active document, `RefPlanes`.
const KEPT_BY_TEST: usize = 3;

/// Lets every collection and property through; `Item` is called as a method.
struct PassAll;

impl ItemsCheck for PassAll {
    fn collection(&self, _: &ObjectType) -> Result<CollectionMembers, ItemsRefusal> {
        let (count, item) = ("Count".to_owned(), "Item".to_owned());
        Ok(CollectionMembers { count, item, item_kind: CallKind::Call })
    }

    fn property(&self, _: &ObjectType, name: &str) -> PropertyCheck {
        PropertyCheck::Readable(name.to_owned())
    }
}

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

    /// The value of a property get on `target`; a refusal stops the test.
    pub(crate) fn get(backend: &ComBackend, target: GenericTarget, member: &str) -> GenericValue {
        let request = GenericRequest {
            kind: CallKind::Get,
            target,
            member: member.to_owned(),
            args: Vec::new(),
        };
        let pass = |_: &ObjectType| Ok::<CallPlan, GenericRefusal>(CallPlan::default());
        let outcome = timed(&format!("se_get {member}"), || backend.generic(&request, &pass));
        match outcome {
            GenericOutcome::Answered(answer) => answer.value,
            GenericOutcome::Refused(refusal) => panic!("se_get {member} was refused: {refusal}"),
        }
    }

    /// The handle of the object a property get on `target` keeps.
    pub(crate) fn kept(backend: &ComBackend, target: GenericTarget, member: &str) -> HandleText {
        match get(backend, target, member) {
            GenericValue::Object(object) => object.handle,
            other => panic!("{member} is not an object: {other:?}"),
        }
    }

    /// The listing of the kept collection `target`, reading `Name`, nothing kept; a refusal
    /// or a listing cut short stops the test.
    pub(crate) fn list(backend: &ComBackend, target: &HandleText) -> ItemsListing {
        let spec = ItemsSpec {
            target: GenericTarget::Handle(target.clone()),
            start: 1,
            limit: 20,
            properties: vec![DEFAULT_PROPERTY.to_owned()],
            keep: false,
        };
        let outcome = timed("se_items", || backend.generic_items(&spec, &PassAll));
        let listing = match outcome {
            ItemsOutcome::Listed(listing) => listing,
            ItemsOutcome::Refused(refusal) => panic!("se_items was refused: {refusal}"),
        };
        assert!(listing.stopped.is_none(), "{:?}", listing.stopped);
        let names: Vec<Option<usize>> = listing.items.iter().map(name_length).collect();
        println!("  {} counted, {} listed, name lengths {names:?}", listing.count, names.len());
        listing
    }

    /// The length of an item's `Name`, `None` when it has none.
    pub(crate) fn name_length(item: &ListedItem) -> Option<usize> {
        match &item.entry {
            ItemEntry::Object(object) => match object.cells.first() {
                Some(Cell::Value(GenericValue::Text(name))) => Some(name.chars().count()),
                _ => None,
            },
            _ => None,
        }
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates a new part, lists the documents and the part's \
            reference planes, and closes the part without saving"]
fn documents_and_reference_planes_are_listed_and_nothing_is_kept() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    // What the session holds besides the generic handles (the new part, registered).
    let before = backend.live_handles().unwrap().unwrap_or(0);

    let documents = kept(&backend, GenericTarget::Application, "Documents");
    let listing = list(&backend, &documents);
    assert!(listing.count >= 1 && !listing.items.is_empty(), "{listing:?}");
    assert!(listing.items.iter().any(|item| name_length(item).is_some()), "{listing:?}");

    let active = kept(&backend, GenericTarget::Application, "ActiveDocument");
    let name = get(&backend, GenericTarget::Handle(active.clone()), "Name");
    let GenericValue::Text(name) = name else { panic!("no name: {name:?}") };
    assert_eq!(Some(name.as_str()), part.name.as_deref(), "the active document is not the part");
    let planes = kept(&backend, GenericTarget::Handle(active), "RefPlanes");
    let listing = list(&backend, &planes);
    assert_eq!((listing.count, listing.items.len()), (BASE_PLANES, BASE_PLANES), "{listing:?}");

    assert_eq!(listing.kept, KEPT_BY_TEST, "only the test's own objects are kept");
    let held = before.checked_add(KEPT_BY_TEST);
    assert_eq!(backend.live_handles().unwrap(), held, "listed items were released");
    let released = backend.generic_release(&ReleaseRequest::All).unwrap();
    assert_eq!(released, ReleaseOutcome::Released { released: KEPT_BY_TEST, kept: 0 });
    let discard = CloseSpec { document: part.id, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = closed.unwrap_or_else(|refusal| panic!("close was refused: {refusal}"));
    assert!(closed.count_dropped(), "{closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
