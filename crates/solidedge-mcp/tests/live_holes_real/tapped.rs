// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapped part of `live_holes_real.rs`: a tapped hole against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it did
//! not create: it creates one new part document with the test block, checks that the active
//! document is that part (by name), and keeps its hole data collection through the generic
//! calls to count it. It places a tapped hole through all, 1/4-20 UNC from the hole database
//! "ANSI Inch", checks the nominal diameter read back and that the volume removed is a
//! cylinder of the minor diameter read back. It places an M6 hole through all from the hole
//! database "ANSI Metric" with its thread modelled, checks that the thread reads back as
//! modelled and that it removed more than a cylinder of the minor diameter (measured: 459.48
//! mm^3 against 379.77 for the cosmetic hole; this needs a pitch on the M6 row of that hole
//! database). It places another such M6 hole to the next face and checks that it removed what
//! was measured, 458.893 mm^3. Then it asks for the size "9/9-99 XX", which no
//! hole database has, and checks that it is refused and leaves the count of hole data as it
//! was. Last it gives the kept handles back and closes the part without saving. Each COM call
//! times out after 30 s; on any error the test stops at once without retrying (the part may
//! then stay open; close it without saving). When Solid Edge is not running it says so and
//! passes.

use solidedge_mcp::backend::generic::{
    CallKind, CallPlan, GenericTarget, GenericValue, HandleText, ObjectType,
};
use solidedge_mcp::backend::{
    CloseSpec, GenericOutcome, GenericRefusal, GenericRequest, ReleaseOutcome, ReleaseRequest,
    Thread, ThreadDepth,
};

use super::*;

/// The hole database and the size of the tapped hole, and that size's nominal diameter.
const STANDARD: &str = "ANSI Inch";
const SIZE: &str = "1/4-20 UNC";
const NOMINAL_M: f64 = 0.00635;
/// The hole database and the size of the hole whose thread is modelled.
const METRIC_STANDARD: &str = "ANSI Metric";
const METRIC_SIZE: &str = "M6";
/// The difference allowed between two modelled threads of one size: the helical faces differ a
/// little with the hole's place (cubic metres; 0.2 cubic millimetres was measured).
const MODELLED_TOLERANCE_M3: f64 = 1e-9;
/// A size no hole database has.
const UNKNOWN_SIZE: &str = "9/9-99 XX";
/// The difference allowed between a diameter read back and the expected one (metres).
const LENGTH_TOLERANCE_M: f64 = 1e-9;

/// The value of a get of `member` on `target`; any refusal or error stops the test.
fn got(backend: &ComBackend, target: GenericTarget, member: &str) -> GenericValue {
    let request =
        GenericRequest { kind: CallKind::Get, target, member: member.to_owned(), args: Vec::new() };
    let check = |_: &ObjectType| Ok::<CallPlan, GenericRefusal>(CallPlan::default());
    let outcome = timed(member, || backend.generic(&request, &check));
    let GenericOutcome::Answered(answer) = outcome else {
        panic!("{member} was refused: {outcome:?}")
    };
    answer.value
}

/// The active document's hole data collection, kept, after checking that the active document
/// is the new part `name`.
fn hole_datas(backend: &ComBackend, name: Option<&str>) -> HandleText {
    let active = got(backend, GenericTarget::ActiveDocument, "Name");
    let GenericValue::Text(active) = active else { panic!("no name: {active:?}") };
    assert_eq!(Some(active.as_str()), name, "the active document is not the new part");
    match got(backend, GenericTarget::ActiveDocument, "HoleDataCollection") {
        GenericValue::Object(datas) => datas.handle,
        other => panic!("not an object: {other:?}"),
    }
}

/// How many hole data the collection holds.
fn count(backend: &ComBackend, datas: &HandleText) -> i64 {
    match got(backend, GenericTarget::Handle(datas.clone()), "Count") {
        GenericValue::Int(n) => n,
        other => panic!("not a count: {other:?}"),
    }
}

/// A right-hand tapped hole of `size` from `standard`, through all, threaded its full depth,
/// the thread modelled when `physical`.
fn threaded((standard, size): (&str, &str), physical: bool) -> HoleShape {
    let (standard, size) = (standard.to_owned(), size.to_owned());
    let depth = ThreadDepth::Full;
    let thread = Thread { standard, size, depth, left_handed: false, physical };
    HoleShape::tapped(thread, HoleExtent::ThroughAll)
}

/// A cosmetic tapped hole of `size` from [`STANDARD`]; see [`threaded`].
fn tapped(size: &str) -> HoleShape {
    threaded((STANDARD, size), false)
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with a tapped hole and closes it \
            without saving"]
fn a_tapped_hole_is_cut_at_its_minor_diameter_and_an_unknown_size_is_refused() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let doc = part.id;
    let height = block(&backend, doc);
    let datas = hole_datas(&backend, part.name.as_deref());

    // A tapped hole through all, off both axes: cut at the minor diameter read back.
    let spec = one_hole(doc, (-10.0, -5.0), &tapped(SIZE));
    let done = timed("hole (tapped)", || backend.hole(&spec));
    let thread = done.holes[0].thread.clone().expect("the thread read back");
    println!("  {thread:?}");
    assert_eq!(thread.description, SIZE);
    let nominal = thread.nominal.expect("the nominal diameter");
    assert!((nominal - NOMINAL_M).abs() <= LENGTH_TOLERANCE_M, "{nominal} m");
    let minor = thread.minor.expect("the minor diameter");
    assert!(minor > 0.0 && minor < nominal, "{minor} m");
    check_hole("tapped hole", &done, spec.shape.cut_at(minor).volume_over(height));

    // An M6 hole through all with its thread modelled: it removes more than the cylinder.
    let spec = one_hole(doc, (10.0, -5.0), &threaded((METRIC_STANDARD, METRIC_SIZE), true));
    let done = timed("hole (physical thread)", || backend.hole(&spec));
    let thread = done.holes[0].thread.clone().expect("the thread read back");
    println!("  {thread:?}, removed {:?} m^3", done.removed_by(0));
    assert_eq!(thread.description, METRIC_SIZE);
    assert!(thread.physical, "the thread was not modelled: {thread:?}");
    assert_eq!(done.holes[0].status, Some(FeatureStatus::Ok));
    let minor = thread.minor.expect("the minor diameter");
    let cylinder = spec.shape.cut_at(minor).volume_over(height);
    let removed = done.removed_by(0).expect("the volume removed");
    assert!(removed > cylinder + HOLE_TOLERANCE_M3, "removed {removed} m^3, cylinder {cylinder}");

    // The same M6 hole to the next face, its thread modelled: in a plain block the next face
    // is the far one, so it removes what the through-all hole did.
    let through_all = threaded((METRIC_STANDARD, METRIC_SIZE), true);
    let shape = HoleShape { extent: HoleExtent::ThroughNext, ..through_all };
    let spec = one_hole(doc, (-10.0, 5.0), &shape);
    let done = timed("hole (physical thread, through next)", || backend.hole(&spec));
    let thread = done.holes[0].thread.clone().expect("the thread read back");
    assert!(thread.physical, "the thread was not modelled: {thread:?}");
    assert_eq!(done.holes[0].status, Some(FeatureStatus::Ok));
    let to_next = done.removed_by(0).expect("the volume removed");
    println!("  removed {to_next} m^3 to the next face, {removed} m^3 through all");
    assert!((to_next - removed).abs() <= MODELLED_TOLERANCE_M3, "{to_next} m^3 against {removed}");

    // A size no hole database has: refused, and its hole data deleted again.
    let before = count(&backend, &datas);
    let spec = one_hole(doc, (10.0, 5.0), &tapped(UNKNOWN_SIZE));
    let err = backend.hole(&spec).expect_err("an unknown size");
    println!("hole (unknown size): {err}");
    assert_eq!(err.kind(), ErrorKind::Failed, "{err}");
    let offered = format!("does not offer the size \"{UNKNOWN_SIZE}\"");
    assert!(err.to_string().contains(&offered), "{err}");
    assert!(err.to_string().contains("the unused hole data was deleted again"), "{err}");
    assert_eq!(count(&backend, &datas), before, "the refused hole data stayed");

    let released = backend.generic_release(&ReleaseRequest::All).unwrap();
    assert!(matches!(released, ReleaseOutcome::Released { kept: 0, .. }), "{released:?}");
    let discard = CloseSpec { document: doc, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = closed.unwrap_or_else(|refusal| panic!("close (discard) was refused: {refusal}"));
    assert!(closed.count_dropped(), "{closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
