// SPDX-License-Identifier: MIT OR Apache-2.0
//! The by-reference part of `live_generic_real.rs`: outputs of real methods.
//!
//! `cargo test -p solidedge-mcp --test live_generic_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it did
//! not create: it creates one new part document, extrudes a 40 x 30 x 20 mm block in it, and
//! checks that the active document is that part (by name). It walks to the block's body and
//! its first edge (`ActiveDocument`, `Models`, `Item(1)`, `Body`, `Edges(1)`, `Item(1)`), then
//! reads by-reference outputs: the edge's parameter range (two numbers), the body's range (two
//! arrays of three numbers) and the edge's faces (a count of 2 and two kept faces). The plans
//! are written here by hand, as the index check would make them from the declared types; the
//! index check itself is tested in `live_generic.rs`. Then it gives every handle back and closes
//! the part without saving. Each COM call times out after 5 s; on any error the test stops at
//! once without retrying (the part may then stay open; close it without saving). When Solid
//! Edge is not running it says so and passes.

use std::time::Instant;

use se_com::automation::{ByRefElement, ByRefKind};
use solidedge_mcp::backend::generic::{GenericAnswer, OutputParam};
use solidedge_mcp::backend::{
    CloseSpec, DocId, Element, ExtrudeSpec, Outcome, Point, Side, SketchSpec, Units,
};

use super::*;

/// The block: half its length and width, and its height (millimetres).
const HALF_X: f64 = 20.0;
const HALF_Y: f64 = 15.0;
const HEIGHT: f64 = 20.0;
/// How many faces meet at an edge of the block.
const FACES_AT_EDGE: usize = 2;
/// How many coordinates a point of a range has.
const RANGE_COORDINATES: usize = 3;
/// The query for all edges, the first item of a collection.
const ALL_EDGES: i64 = 1;
const FIRST: i64 = 1;

/// A point given in millimetres.
fn mm(x: f64, y: f64) -> Point {
    let m = Units::Millimetre.metres();
    Point { x: x * m, y: y * m }
}

/// The block's outline on plane 1, as four lines.
fn outline() -> Vec<Element> {
    let (x, y) = (HALF_X, HALF_Y);
    let corners = [mm(-x, -y), mm(x, -y), mm(x, y), mm(-x, y)];
    let next = corners.iter().cycle().skip(1);
    corners.iter().zip(next).map(|(&start, &end)| Element::Line { start, end }).collect()
}

/// The answer of one backend call; any error stops the test at once.
fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> T {
    let started = Instant::now();
    let result = call();
    stop_on(label, started.elapsed(), result).unwrap_or_else(|| panic!("{label}: not running"))
}

/// The done answer of a document call; a refusal stops the test.
fn done<T>(label: &str, outcome: Outcome<T>) -> T {
    outcome.unwrap_or_else(|refusal| panic!("{label} was refused: {refusal}"))
}

/// The 40 x 30 x 20 mm block on plane 1, extruded to its right.
fn block(backend: &ComBackend, doc: DocId) {
    let spec = SketchSpec::new(doc, 1, outline(), None).unwrap();
    let sketched = timed("sketch (block)", || backend.sketch(&spec));
    let sketch = sketched.id.expect("the block's profile");
    let distance = HEIGHT * Units::Millimetre.metres();
    let spec = ExtrudeSpec { document: doc, sketch, extent: distance.into(), side: Side::Right };
    let extruded = timed("extrude (block)", || backend.extrude(&spec));
    assert!(extruded.volume.is_some_and(|v| v > 0.0), "{:?}", extruded.volume);
}

/// The planned output `name` at `position`.
fn output(position: usize, name: &str, element: ByRefElement, array: bool) -> OutputParam {
    OutputParam { position, name: name.to_owned(), kind: ByRefKind { element, array } }
}

/// The plan of a call with `outputs` and no array of objects.
fn with_outputs(outputs: Vec<OutputParam>) -> CallPlan {
    CallPlan { outputs, ..CallPlan::default() }
}

/// Runs one get or call with a check that answers `plan`; any refusal or error stops the test.
fn answered(backend: &ComBackend, request: &GenericRequest, plan: &CallPlan) -> GenericAnswer {
    let check = |_: &ObjectType| Ok::<CallPlan, GenericRefusal>(plan.clone());
    let label = format!("{} {}", request.kind.tool(), request.member);
    let outcome = timed(&label, || backend.generic(request, &check));
    let GenericOutcome::Answered(answer) = outcome else {
        panic!("{label} was refused: {outcome:?}")
    };
    let outputs: Vec<String> = answer.outputs.iter().map(|o| shown(&o.value)).collect();
    println!("  {}; outputs {outputs:?}; {} kept", shown(&answer.value), answer.kept);
    answer
}

/// The handle of the object `member` of `target` answers, with `args`.
fn walk(backend: &ComBackend, target: GenericTarget, step: Step<'_>) -> HandleText {
    let (kind, member, args) = step;
    let mut asked = request(kind, target, member);
    asked.args = args.iter().map(|&n| GenericArg::Scalar(Scalar::Int(n))).collect();
    kept_handle(&answered(backend, &asked, &CallPlan::default()).value)
}

/// One step of a walk: how, which member, its integer arguments.
type Step<'a> = (CallKind, &'a str, &'a [i64]);

/// A call of `member` on `target` with `{"out": true}` for each planned output.
fn outputs_of(
    backend: &ComBackend,
    (target, member): (&HandleText, &str),
    plan: &CallPlan,
) -> GenericAnswer {
    let mut asked = request(CallKind::Call, GenericTarget::Handle(target.clone()), member);
    asked.args = vec![GenericArg::Out; plan.outputs.len()];
    let answer = answered(backend, &asked, plan);
    assert_eq!(answer.outputs.len(), plan.outputs.len(), "{member}: {answer:?}");
    answer
}

/// The numbers of an array output of `size` numbers.
fn numbers(value: &GenericValue, size: usize) -> Vec<f64> {
    let GenericValue::Array(items) = value else { panic!("not an array: {value:?}") };
    assert_eq!(items.len(), size, "{value:?}");
    items.iter().map(number).collect()
}

fn number(value: &GenericValue) -> f64 {
    match value {
        GenericValue::Number(n) => *n,
        other => panic!("not a number: {other:?}"),
    }
}

/// The active document is the new part: its `Name` is the part's.
fn active_part(backend: &ComBackend, name: Option<&str>) -> HandleText {
    let step = (CallKind::Get, "ActiveDocument", &[][..]);
    let document = walk(backend, GenericTarget::Application, step);
    let asked = request(CallKind::Get, GenericTarget::Handle(document.clone()), "Name");
    let answer = answered(backend, &asked, &CallPlan::default());
    let GenericValue::Text(active) = answer.value else { panic!("no name: {:?}", answer.value) };
    assert_eq!(Some(active.as_str()), name, "the active document is not the new part");
    document
}

/// The edge's parameter range: two numbers, the first below the second.
fn parameter_range(backend: &ComBackend, edge: &HandleText) {
    let low = output(0, "Low", ByRefElement::F64, false);
    let plan = with_outputs(vec![low, output(1, "High", ByRefElement::F64, false)]);
    let answer = outputs_of(backend, (edge, "GetParamExtents"), &plan);
    let [low, high] = [&answer.outputs[0].value, &answer.outputs[1].value].map(number);
    assert!(low < high, "{low} {high}");
}

/// The body's range: two points, each coordinate of the first below the second's.
fn body_range(backend: &ComBackend, body: &HandleText) {
    let low = output(0, "Low", ByRefElement::F64, true);
    let high = output(1, "High", ByRefElement::F64, true);
    let answer = outputs_of(backend, (body, "GetRange"), &with_outputs(vec![low, high]));
    let low = numbers(&answer.outputs[0].value, RANGE_COORDINATES);
    let high = numbers(&answer.outputs[1].value, RANGE_COORDINATES);
    assert!(low.iter().zip(&high).all(|(l, h)| l < h), "{low:?} {high:?}");
}

/// The edge's faces: a count of 2 and two kept objects; answers how many handles are kept.
fn faces(backend: &ComBackend, edge: &HandleText) -> usize {
    let count = output(0, "Count", ByRefElement::I32, false);
    let plan = with_outputs(vec![count, output(1, "Faces", ByRefElement::Object, true)]);
    let answer = outputs_of(backend, (edge, "GetFaces"), &plan);
    let expected = i64::try_from(FACES_AT_EDGE).unwrap();
    assert_eq!(answer.outputs[0].value, GenericValue::Int(expected), "{answer:?}");
    let GenericValue::Array(faces) = &answer.outputs[1].value else { panic!("{answer:?}") };
    assert_eq!(faces.len(), FACES_AT_EDGE, "{faces:?}");
    assert!(faces.iter().all(|face| matches!(face, GenericValue::Object(_))), "{faces:?}");
    answer.kept
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with a block, reads outputs from it \
            and closes it without saving"]
fn outputs_of_real_methods_come_back_as_numbers_arrays_and_handles() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    block(&backend, part.id);
    // What the session holds besides the generic handles (the new part, if registered).
    let before = backend.live_handles().unwrap().unwrap_or(0);
    let document = active_part(&backend, part.name.as_deref());
    let models = walk(&backend, GenericTarget::Handle(document), (CallKind::Get, "Models", &[]));
    let model = walk(&backend, GenericTarget::Handle(models), (CallKind::Call, "Item", &[FIRST]));
    let body = walk(&backend, GenericTarget::Handle(model), (CallKind::Get, "Body", &[]));
    let edges = (CallKind::Get, "Edges", &[ALL_EDGES][..]);
    let edges = walk(&backend, GenericTarget::Handle(body.clone()), edges);
    let edge = walk(&backend, GenericTarget::Handle(edges), (CallKind::Call, "Item", &[FIRST]));

    parameter_range(&backend, &edge);
    body_range(&backend, &body);
    let kept = faces(&backend, &edge);
    let held = before.checked_add(kept);
    assert_eq!(backend.live_handles().unwrap(), held, "the walk and the faces are kept");

    let released = backend.generic_release(&ReleaseRequest::All).unwrap();
    assert_eq!(released, ReleaseOutcome::Released { released: kept, kept: 0 });
    let discard = CloseSpec { document: part.id, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = done("close (discard)", closed);
    assert!(closed.count_dropped(), "{closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
