// SPDX-License-Identifier: MIT OR Apache-2.0
//! The modeling calls against a scripted [`Automation`] double (no Solid Edge): the call
//! sequence, the arguments (metres, radians, the typed profile array), the registry, and that
//! every handle outside the registry is released on every path. Names and numbers are
//! invented, except the constants the code under test sends or compares.

use std::f64::consts::FRAC_PI_2;

use se_com::automation::{Target, Value};

use self::fake::{Answer, Fake, disconnected, refused, timeout};
use super::{Registry, extrude, part_new, revolve, run, sketch};
use crate::backend::com::{Automation, Reader};
use crate::backend::constraints::{DIM_DRIVEN, DIM_DRIVING, DimensionDone};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::{
    DocId, Element, ExtrudeSpec, FeatureDone, MAX_DOCUMENTS, Point, Registered, RevolveSpec, Side,
    SketchDone, SketchId, SketchSpec,
};
use crate::backend::{BackendError, DocumentKind, ErrorKind};

mod added;
mod closed;
mod cutout;
mod extent;
pub(in crate::backend::com) mod fake;
mod from_to;
mod hole;
mod hole_from_to;
mod hole_options;
mod hole_pipe;
mod hole_taper;
mod hole_tolerances;
mod part;
mod plane;
mod registry;
mod suppress;
mod sweep;
mod tapped;
mod through_next;
mod unfinished;
mod variable;
mod volume;

/// Metres per inch.
const IN: f64 = 0.0254;
/// What the scripted dimensions measure: the circle's diameter, the axis's length and the
/// circle centre's distance from either base axis (metres).
const DIAMETER: f64 = 0.25 * IN;
const AXIS_LENGTH: f64 = IN;
const OFFSET: f64 = 0.5 * IN;
const STATUS_OK: i64 = 1_216_476_310;
/// The ids the first document and sketch get.
const DOC: DocId = DocId(1);
const SKETCH: SketchId = SketchId(1);
/// What the first feature sends: the profile in a typed array, `igRight`, then the size.
const FIRST_REVOLVE: &str = "call models.AddFiniteRevolvedProtrusion(1,objects[profile],axis,2,";
/// See [`FIRST_REVOLVE`].
const FIRST_EXTRUDE: &str = "call models.AddFiniteExtrudedProtrusion(1,objects[profile],2,0.0254)";

/// A Solid Edge whose `Documents.Add` gives a synchronous part, `doc`, and whose objects answer
/// what the modeling calls ask: the dimensions measure what is drawn and turn driving when
/// made so, the profile ends valid, a profile set can be deleted, the window frames, and the
/// first model's body is one shell.
fn model() -> Fake {
    let mut f = Fake::default();
    f.obj("app", "Documents", "docs");
    f.obj("docs", "Add(SolidEdge.PartDocument)", "doc");
    f.val("doc", "Name", Value::Str("Part1".to_owned()));
    f.val("doc", "Type", Value::Int(1));
    f.val("doc", "ModelingMode", Value::Int(1));
    f.obj("doc", "RefPlanes", "planes");
    f.val("planes", "Count", Value::Int(3));
    for (index, plane) in [("Item(1)", "plane1"), ("Item(2)", "plane2"), ("Item(3)", "plane3")] {
        f.obj("planes", index, plane);
    }
    f.val("plane3", "Name", Value::Str("Side".to_owned()));
    f.obj("doc", "ProfileSets", "sets");
    f.obj("sets", "Add", "set");
    f.obj("set", "Profiles", "profiles");
    f.obj("profiles", "Add", "profile");
    f.obj("profile", "Circles2d", "circles");
    f.obj("circles", "AddByCenterRadius", "circle");
    f.obj("profile", "Lines2d", "lines");
    f.obj("lines", "AddBy2Points", "line");
    f.obj("profile", "ProjectRefPlane(plane1)", "basex");
    f.obj("profile", "ProjectRefPlane(plane2)", "basey");
    f.val("basex", "Angle", Value::Float(0.0));
    f.val("basey", "Angle", Value::Float(FRAC_PI_2));
    f.obj("profile", "Relations2d", "rels");
    f.obj("rels", "AddColinear", "rel");
    f.obj("rels", "AddPointOn", "rel");
    f.obj("profile", "Dimensions", "dims");
    for (method, dim, value) in [
        ("AddCircularDiameter", "diam", DIAMETER),
        ("AddLength", "len", AXIS_LENGTH),
        ("AddDistanceBetweenObjects", "dist", OFFSET),
    ] {
        f.obj("dims", method, dim);
        f.val(dim, "Value", Value::Float(value));
        f.val(dim, "StatusOfDimension", Value::Int(DIM_DRIVEN));
        f.effect((dim, "Constraint"), (dim, "StatusOfDimension"), Value::Int(DIM_DRIVING));
        f.val(dim, "VariableTableName", Value::Str("V1".to_owned()));
        f.val(dim, "Delete", Value::Empty);
    }
    f.obj("profile", "SetAxisOfRevolution", "axis");
    f.val("profile", "End", Value::Int(0));
    f.val("set", "IsUnderDefined", Value::Bool(false));
    f.val("set", "Delete", Value::Empty);
    f.obj("doc", "Windows", "windows");
    f.obj("windows", "Item(1)", "window");
    f.obj("window", "View", "view");
    f.val("view", "ApplyNamedView(iso)", Value::Empty);
    f.val("view", "Fit", Value::Empty);
    f.obj("doc", "DesignEdgebarFeatures", "feats");
    f.val("feats", "Count", Value::Int(3));
    f.obj("feats", "Item(3)", "feat");
    f.val("feat", "Name", Value::Str("Protrusion 1".to_owned()));
    f.val("feat", "Status", Value::Int(STATUS_OK));
    f.obj("doc", "Models", "models");
    f.val("models", "Count", Value::Int(0));
    f.obj("models", "AddFiniteExtrudedProtrusion", "model");
    f.obj("models", "AddFiniteRevolvedProtrusion", "model");
    f.obj("models", "Item(1)", "model");
    f.obj("model", "ExtrudedProtrusions", "protrusions");
    f.obj("model", "RevolvedProtrusions", "protrusions");
    f.obj("protrusions", "AddFinite", "protrusion");
    f.obj("model", "Body", "body");
    f.val("body", "Volume", Value::Float(2.5e-6));
    f.obj("body", "Shells", "shells");
    f.val("shells", "Count", Value::Int(1));
    f
}

/// One modeling call as the backend runs it; no release may be left for a later call.
fn step<T>(
    fake: &Fake,
    registry: &mut Registry,
    act: impl FnOnce(&mut Reader<'_, Fake>, &mut Registry) -> Result<T, BackendError>,
) -> Result<T, BackendError> {
    let mut leftover = Vec::new();
    let mut item = None;
    let result = run(fake, &mut leftover, &mut item, registry, act);
    assert!(leftover.is_empty(), "releases refused: {leftover:?}");
    result
}

fn inch(x: f64, y: f64) -> Point {
    Point { x: x * IN, y: y * IN }
}

/// A circle of 1/4 in diameter centred at (1/2, 1/2) in on plane 3, with or without the axis
/// (0, 0)-(0, 1) in: two relations (with the axis) and up to four dimensions.
fn ring(document: DocId, with_axis: bool) -> SketchSpec {
    let circle = Element::Circle { centre: inch(0.5, 0.5), radius: DIAMETER / 2.0 };
    let axis = with_axis.then(|| (inch(0.0, 0.0), inch(0.0, 1.0)));
    SketchSpec::new(document, 3, vec![circle], axis).unwrap()
}

/// A registry holding `doc-1` with the ring on it as `sketch-1`; the log starts empty.
fn sketched(fake: &Fake, with_axis: bool) -> Registry {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    let spec = ring(DocId(1), with_axis);
    let done = step(fake, &mut registry, |r, g| sketch(r, g, &spec)).unwrap();
    assert_eq!(done.id, Some(SketchId(1)));
    fake.clear_log();
    registry
}

fn sketch_ring(fake: &Fake) -> (Result<SketchDone, BackendError>, Registry) {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    let done = step(fake, &mut registry, |r, g| sketch(r, g, &ring(DocId(1), true)));
    (done, registry)
}

fn revolve_quarter(fake: &Fake, registry: &mut Registry) -> Result<FeatureDone, BackendError> {
    let spec = RevolveSpec { document: DOC, sketch: SKETCH, angle: FRAC_PI_2, side: Side::Right };
    step(fake, registry, |r, g| revolve(r, g, &spec))
}

fn extrude_inch(fake: &Fake, registry: &mut Registry) -> Result<FeatureDone, BackendError> {
    let spec = ExtrudeSpec { document: DOC, sketch: SKETCH, extent: IN.into(), side: Side::Right };
    step(fake, registry, |r, g| extrude(r, g, &spec))
}

fn position(log: &[String], line: &str) -> usize {
    log.iter().position(|l| l == line).unwrap_or_else(|| panic!("no {line:?} in {log:?}"))
}

/// Whether anything that could change the model was sent: every call and put does.
fn changed(fake: &Fake) -> bool {
    fake.log().iter().any(|l| l.starts_with("call ") || l.starts_with("put "))
}

#[test]
fn a_new_part_is_registered_as_doc_1_and_only_its_handle_stays_live() {
    let fake = model();
    let mut registry = Registry::default();
    let part = step(&fake, &mut registry, part_new).unwrap();
    assert_eq!((part.id, part.name.as_deref()), (DocId(1), Some("Part1")));
    assert_eq!(part.kind, Some(DocumentKind::Part));
    assert_eq!(registry.view().documents, [DocId(1)]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_synchronous_part_is_switched_to_ordered_with_one_put() {
    let fake = model();
    let part = step(&fake, &mut Registry::default(), part_new).unwrap();
    assert_eq!((part.mode_before, part.switched_to_ordered), (Some(1), true));
    let puts: Vec<String> = fake.log().into_iter().filter(|l| l.starts_with("put ")).collect();
    assert_eq!(puts, ["put doc.ModelingMode=2"]);
}

#[test]
fn an_ordered_part_gets_no_put() {
    let mut fake = model();
    fake.val("doc", "ModelingMode", Value::Int(2));
    let part = step(&fake, &mut Registry::default(), part_new).unwrap();
    assert_eq!((part.mode_before, part.switched_to_ordered), (Some(2), false));
    assert!(!fake.log().iter().any(|l| l.starts_with("put ")), "{:?}", fake.log());
}

#[test]
fn a_failure_after_documents_add_keeps_the_document_registered_and_names_it() {
    let mut fake = model();
    fake.refuse_put("doc", "ModelingMode");
    let mut registry = Registry::default();
    let err = step(&fake, &mut registry, part_new).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert!(cause.contains("registered as doc-1"), "{cause}");
    assert_eq!(registry.view().documents, [DocId(1)]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn the_document_cap_with_every_document_open_reads_their_names_and_refuses_before_adding() {
    let fake = model();
    let mut registry = Registry::default();
    for _ in 0..MAX_DOCUMENTS {
        step(&fake, &mut registry, part_new).unwrap();
    }
    fake.clear_log();
    let err = step(&fake, &mut registry, part_new).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert_eq!(fake.log(), vec!["get doc.Name".to_owned(); MAX_DOCUMENTS]);
    assert_eq!(registry.view().documents.len(), MAX_DOCUMENTS);
}

#[test]
fn sketch_geometry_reaches_solid_edge_in_metres() {
    let fake = model();
    sketch_ring(&fake).0.unwrap();
    let log = fake.log();
    for sent in [
        "call planes.Item(3)",
        "call profiles.Add(plane3)",
        "call circles.AddByCenterRadius(0.0127,0.0127,0.003175)",
        "call lines.AddBy2Points(0,0,0,0.0254)",
        "call profile.SetAxisOfRevolution(line)",
        "call profile.End(1)",
    ] {
        assert!(log.iter().any(|l| l == sent), "no {sent:?} in {log:?}");
    }
}

#[test]
fn a_valid_profile_is_registered() {
    let fake = model();
    let (done, registry) = sketch_ring(&fake);
    let done = done.unwrap();
    assert_eq!((done.id, done.status, done.axis), (Some(SketchId(1)), 0, true));
    assert_eq!(registry.view().sketches, [(SketchId(1), DocId(1), true)]);
}

#[test]
fn a_refused_profile_is_not_registered_and_nothing_extra_stays_live() {
    let mut fake = model();
    fake.val("profile", "End", Value::Int(1));
    let (done, registry) = sketch_ring(&fake);
    let done = done.unwrap();
    assert_eq!((done.id, done.status), (None, 1));
    assert!(registry.view().sketches.is_empty());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn after_a_sketch_only_the_document_profile_and_axis_stay_live() {
    let fake = model();
    sketch_ring(&fake).0.unwrap();
    assert_eq!(fake.live_names(), ["axis", "doc", "profile"]);
}

#[test]
fn under_definition_reaches_the_report() {
    let cases = [
        (Some(Value::Bool(true)), Some(true)),
        (Some(Value::Bool(false)), Some(false)),
        (None, None),
    ];
    for (answer, expected) in cases {
        let mut fake = model();
        match answer {
            Some(value) => fake.val("set", "IsUnderDefined", value),
            None => fake.unset("set", "IsUnderDefined"),
        }
        let done = sketch_ring(&fake).0.unwrap();
        assert_eq!(done.constraints.under_defined, expected);
    }
}

#[test]
fn a_new_dimension_is_made_driving() {
    let fake = model();
    let done = sketch_ring(&fake).0.unwrap();
    assert!(fake.log().contains(&"put diam.Constraint=true".to_owned()));
    let diameter = DimensionDone {
        label: "diameter of element 1".to_owned(),
        variable: Some("V1".to_owned()),
        status: Some(DIM_DRIVING),
        value: Some(DIAMETER),
    };
    assert!(done.constraints.dimensions.contains(&diameter), "{:?}", done.constraints);
    assert_eq!(done.constraints.dimensions.len(), 4);
    assert!(done.constraints.dimensions_refused.is_empty());
}

#[test]
fn a_distance_measures_along_its_axis_before_its_value_is_read() {
    let fake = model();
    sketch_ring(&fake).0.unwrap();
    let on_distances: Vec<String> =
        fake.log().into_iter().filter(|l| l.contains(" dist.")).collect();
    let one = [
        "put dist.MeasurementAxisDirection=true",
        "get dist.Value",
        "put dist.Constraint=true",
        "get dist.StatusOfDimension",
        "get dist.VariableTableName",
    ];
    assert_eq!(on_distances, [one, one].concat());
}

#[test]
fn a_dimension_measuring_something_else_is_deleted_and_never_made_driving() {
    let mut fake = model();
    fake.val("diam", "Value", Value::Float(DIAMETER * 3.0));
    let done = sketch_ring(&fake).0.unwrap();
    let log = fake.log();
    assert!(!log.iter().any(|l| l.starts_with("put diam.Constraint")), "{log:?}");
    assert!(log.contains(&"call diam.Delete".to_owned()), "{log:?}");
    let refused = &done.constraints.dimensions_refused;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].0, "diameter of element 1");
    assert!(refused[0].1.contains("not the drawn size") && refused[0].1.contains("removed"));
    assert!(!done.constraints.dimensions.iter().any(|d| d.label.starts_with("diameter")));
}

#[test]
fn a_redundant_dimension_is_deleted_and_reported_refused() {
    let mut fake = model();
    // Driving it is accepted, but it stays driven: the sketch already fixes it.
    fake.no_effects_on("diam");
    let done = sketch_ring(&fake).0.unwrap();
    let log = fake.log();
    assert!(log.contains(&"put diam.Constraint=true".to_owned()), "{log:?}");
    assert!(log.contains(&"call diam.Delete".to_owned()), "{log:?}");
    let refused = &done.constraints.dimensions_refused;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].0, "diameter of element 1");
    assert!(refused[0].1.contains(&format!("status Some({DIM_DRIVEN})")), "{refused:?}");
    assert_eq!(done.constraints.dimensions.len(), 3);
}

#[test]
fn a_refused_relation_is_reported_and_the_sketch_goes_on() {
    let mut fake = model();
    fake.fail("rels", "AddColinear", refused);
    let (done, registry) = sketch_ring(&fake);
    let done = done.unwrap();
    let report = &done.constraints;
    assert_eq!(report.relations_refused.len(), 1, "{report:?}");
    assert!(report.relations_refused[0].0.starts_with("colinear: the axis"), "{report:?}");
    assert_eq!(report.relations, ["point on: the axis start on the base x axis"]);
    assert_eq!(done.id, Some(SketchId(1)));
    assert_eq!(registry.view().sketches.len(), 1);
}

#[test]
fn a_first_feature_goes_through_models_with_a_typed_profile_array() {
    let fake = model();
    let mut registry = sketched(&fake, true);
    let done = revolve_quarter(&fake, &mut registry).unwrap();
    assert_eq!(done.method, "Models.AddFiniteRevolvedProtrusion");
    let sent = format!("{FIRST_REVOLVE}{FRAC_PI_2})");
    assert!(fake.log().contains(&sent), "{:?}", fake.log());

    let fake = model();
    let mut registry = sketched(&fake, false);
    let done = extrude_inch(&fake, &mut registry).unwrap();
    assert_eq!(done.method, "Models.AddFiniteExtrudedProtrusion");
    assert!(fake.log().contains(&FIRST_EXTRUDE.to_owned()), "{:?}", fake.log());
}

#[test]
fn a_later_feature_goes_through_the_models_protrusions() {
    let mut fake = model();
    fake.val("models", "Count", Value::Int(1));
    let mut registry = sketched(&fake, true);
    let done = revolve_quarter(&fake, &mut registry).unwrap();
    assert_eq!(done.method, "RevolvedProtrusions.AddFinite");
    let log = fake.log();
    assert!(log.contains(&"get model.RevolvedProtrusions".to_owned()), "{log:?}");
    let sent = format!("call protrusions.AddFinite(profile,axis,1,2,{FRAC_PI_2})");
    assert!(log.contains(&sent), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("call models.AddFinite")), "{log:?}");

    let done = extrude_inch(&fake, &mut registry).unwrap();
    assert_eq!(done.method, "ExtrudedProtrusions.AddFinite");
    assert!(fake.log().contains(&"call protrusions.AddFinite(profile,1,2,0.0254)".to_owned()));
}

#[test]
fn revolving_a_sketch_without_an_axis_is_not_found_and_changes_nothing() {
    let fake = model();
    let mut registry = sketched(&fake, false);
    let err = revolve_quarter(&fake, &mut registry).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(!changed(&fake), "{:?}", fake.log());
}

#[test]
fn a_sketch_of_another_document_is_not_found() {
    let fake = model();
    let mut registry = sketched(&fake, false);
    step(&fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    let spec = ExtrudeSpec {
        document: DocId(2),
        sketch: SketchId(1),
        extent: IN.into(),
        side: Side::Left,
    };
    let err = step(&fake, &mut registry, |r, g| extrude(r, g, &spec)).unwrap_err();
    let expected = "sketch sketch-1 in doc-2 (it belongs to doc-1)".to_owned();
    assert_eq!(err, BackendError::NotFound { what: expected });
    assert!(!changed(&fake), "{:?}", fake.log());
}

#[test]
fn the_profile_is_hidden_and_the_window_framed_after_a_feature() {
    let fake = model();
    let mut registry = sketched(&fake, false);
    extrude_inch(&fake, &mut registry).unwrap();
    let log = fake.log();
    let added = position(&log, FIRST_EXTRUDE);
    let hidden = position(&log, "put profile.Visible=false");
    let named = position(&log, "call view.ApplyNamedView(iso)");
    let fitted = position(&log, "call view.Fit");
    assert!(added < hidden && hidden < named && named < fitted, "{log:?}");
}

#[test]
fn a_refused_view_or_visibility_does_not_fail_the_feature() {
    let mut fake = model();
    fake.refuse_put("profile", "Visible");
    fake.fail("view", "ApplyNamedView(iso)", refused);
    let mut registry = sketched(&fake, false);
    let done = extrude_inch(&fake, &mut registry).unwrap();
    assert_eq!(done.method, "Models.AddFiniteExtrudedProtrusion");
}

#[test]
fn a_feature_reports_the_last_feature_and_the_body_and_releases_the_rest() {
    let fake = model();
    let mut registry = sketched(&fake, true);
    let done = revolve_quarter(&fake, &mut registry).unwrap();
    assert_eq!((done.before, done.after), (Some(3), Some(3)));
    let last = done.feature.unwrap();
    assert_eq!((last.position, last.status), (2, Some(FeatureStatus::Ok)));
    assert_eq!((done.volume, done.shells), (Some(2.5e-6), Some(1)));
    assert_eq!(fake.live_names(), ["axis", "doc", "profile"]);
}

#[test]
fn a_disconnect_partway_clears_the_registry_and_leaves_no_live_handle() {
    let mut fake = model();
    fake.fail("circles", "AddByCenterRadius", disconnected);
    let (done, registry) = sketch_ring(&fake);
    assert_eq!(done.unwrap_err().kind(), ErrorKind::Disconnected);
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}

#[test]
fn a_timeout_partway_keeps_the_registry_and_releases_the_calls_other_handles() {
    let mut fake = model();
    fake.fail("circles", "AddByCenterRadius", timeout);
    let (done, registry) = sketch_ring(&fake);
    assert_eq!(done.unwrap_err().kind(), ErrorKind::Timeout);
    assert_eq!(registry.view().documents, [DocId(1)]);
    assert_eq!(fake.live_names(), ["doc"]);
}

/// The fake answers as scripted; it must, or the tests above prove nothing.
#[test]
fn the_fake_logs_arguments_and_mints_live_objects() {
    let mut fake = model();
    fake.set("app", "Probe", Answer::Val(Value::Int(7)));
    let target = Target::Root;
    assert_eq!(fake.get(target, "Probe", &[]).unwrap(), Value::Int(7));
    let Value::Object(docs) = fake.get(target, "Documents", &[]).unwrap() else { panic!() };
    assert_eq!(fake.live_names(), ["docs"]);
    fake.release(docs).unwrap();
    assert!(fake.live_names().is_empty());
    assert_eq!(fake.log(), ["get app.Probe", "get app.Documents"]);
}
