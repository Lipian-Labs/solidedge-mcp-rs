// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_hole` against the scripted double: the hole data arguments and their check, one
//! profile, hole data and feature per centre, the driving dimensions, a failed hole deleted
//! again, the volumes, and the handles released on every path.

use se_com::automation::Value;

use super::fake::{Fake, disconnected, refused, timeout};
use super::{DIAMETER, DOC, IN, OFFSET, STATUS_OK, changed, model, position, step};
use crate::backend::com::modeling::{Registry, hole, part_new};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::hole::{
    HoleDone, HoleExtent, HoleKind, HoleOptions, HoleShape, HoleSpec, Located,
};
use crate::backend::modeling::{Point, Side, Units};
use crate::backend::{BackendError, ErrorKind};

/// `Status` numbers of a failed and a warned feature.
const STATUS_FAILED: i64 = 1_216_476_311;
const STATUS_WARNED: i64 = 1_216_476_312;
/// The body's volume before and after a scripted hole (cubic metres).
const BEFORE: f64 = 2.5e-6;
pub(super) const AFTER: f64 = 2.4e-6;
/// A counterbore's depth (metres).
const RECESS: f64 = 0.125 * IN;
/// A centre off both axes, where the scripted dimensions measure right.
pub(super) const OFF_AXES: (f64, f64) = (OFFSET, OFFSET);
/// The `Holes` methods that add a hole.
const ADDS: [&str; 6] = [
    "AddFinite",
    "AddThroughAll",
    "AddThroughNext",
    "AddFiniteEx",
    "AddThroughAllEx",
    "AddThroughNextEx",
];
/// The two dimension calls of [`OFF_AXES`]: from the y axis for x, from the x axis for y.
const DIM_X: &str =
    "call dims.AddDistanceBetweenObjects(basey,0,0.0127,0,false,centre,0.0127,0.0127,0,true)";
const DIM_Y: &str =
    "call dims.AddDistanceBetweenObjects(basex,0.0127,0,0,false,centre,0.0127,0.0127,0,true)";

fn through(kind: HoleKind) -> HoleShape {
    HoleShape { diameter: DIAMETER, kind, extent: HoleExtent::ThroughAll }
}

fn finite(kind: HoleKind) -> HoleShape {
    let extent = HoleExtent::Finite { depth: IN, bottom_angle_deg: None };
    HoleShape { diameter: DIAMETER, kind, extent }
}

fn counterbore() -> HoleKind {
    HoleKind::Counterbore { diameter: OFFSET, depth: RECESS }
}

fn countersink() -> HoleKind {
    HoleKind::Countersink { diameter: OFFSET, angle_deg: 82.0 }
}

/// A part with a body whose hole data answers what `shape` asks, whose holes (added plainly or
/// with a physical thread) come out OK as `Hole_1` and lower the volume to [`AFTER`].
pub(super) fn drilled(shape: &HoleShape) -> Fake {
    let mut f = model();
    f.val("models", "Count", Value::Int(1));
    f.obj("model", "Holes", "holes");
    f.obj("doc", "HoleDataCollection", "datas");
    f.obj("datas", "Add", "data");
    f.val("data", "HoleType", Value::Int(shape.kind.type_number()));
    f.val("data", "HoleDiameter", Value::Float(shape.diameter));
    match shape.kind {
        // A tapered hole's taper reads back what was put.
        HoleKind::Simple | HoleKind::Tapped(_) | HoleKind::Tapered(_) => {}
        HoleKind::Counterbore { diameter, depth } => {
            f.val("data", "CounterboreDiameter", Value::Float(diameter));
            f.val("data", "CounterboreDepth", Value::Float(depth));
        }
        HoleKind::Countersink { diameter, angle_deg } => {
            f.val("data", "CountersinkDiameter", Value::Float(diameter));
            f.val("data", "CountersinkAngle", Value::Float(angle_deg));
        }
        HoleKind::Counterdrill { diameter, depth, angle_deg } => {
            f.val("data", "CounterboreDiameter", Value::Float(diameter));
            f.val("data", "HeadClearance", Value::Float(depth));
            f.val("data", "CountersinkAngle", Value::Float(angle_deg));
        }
    }
    f.obj("profile", "Holes2d", "centres");
    f.obj("centres", "Add", "centre");
    for member in ADDS {
        f.obj("holes", member, "hole");
        f.effect(("holes", member), ("body", "Volume"), Value::Float(AFTER));
    }
    f.val("hole", "Status", Value::Int(STATUS_OK));
    f.val("hole", "Name", Value::Str("Hole_1".to_owned()));
    f.val("hole", "Depth", Value::Float(IN));
    f.val("hole", "Delete", Value::Empty);
    f.val("set", "Delete", Value::Empty);
    f
}

/// A registry holding `doc-1`; the log starts empty.
pub(super) fn parted(fake: &Fake) -> Registry {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    registry
}

/// Holes of `shape` at `centres` (metres) on plane 3, into its right side, without options.
pub(super) fn spec(centres: &[(f64, f64)], shape: HoleShape) -> HoleSpec {
    let centres = centres.iter().map(|&(x, y)| Point { x, y }).collect();
    let (document, side, units) = (DOC, Side::Right, Units::Inch);
    let options = HoleOptions::default();
    HoleSpec { document, plane: 3, side, centres, shape, options, units }.checked().unwrap()
}

pub(super) fn place(
    fake: &Fake,
    registry: &mut Registry,
    spec: &HoleSpec,
) -> Result<HoleDone, BackendError> {
    step(fake, registry, |r, g| hole(r, g, spec))
}

/// One hole of `shape` at [`OFF_AXES`] in a fresh part.
pub(super) fn one(fake: &Fake, shape: HoleShape) -> Result<HoleDone, BackendError> {
    place(fake, &mut parted(fake), &spec(&[OFF_AXES], shape))
}

/// How many log lines start with `prefix`.
pub(super) fn count(fake: &Fake, prefix: &str) -> usize {
    fake.log().iter().filter(|l| l.starts_with(prefix)).count()
}

/// The cause of a failed call.
pub(super) fn cause(result: Result<HoleDone, BackendError>) -> String {
    match result {
        Err(BackendError::Failed { cause }) => cause,
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_kind_sends_its_own_hole_data_arguments() {
    for (kind, sent) in [
        (HoleKind::Simple, "call datas.Add(33,0.00635)"),
        (counterbore(), "call datas.Add(34,0.00635,0.0127,0.003175)"),
        // The two zeros stand for the counterbore, or the countersink would be ignored.
        (countersink(), "call datas.Add(35,0.00635,0,0,0.0127,82)"),
    ] {
        let fake = drilled(&through(kind.clone()));
        one(&fake, through(kind)).unwrap();
        position(&fake.log(), sent);
    }
}

#[test]
fn a_v_bottom_is_put_in_degrees_after_the_add_and_read_back() {
    let extent = HoleExtent::Finite { depth: IN, bottom_angle_deg: Some(118.0) };
    let shape = HoleShape { diameter: DIAMETER, kind: HoleKind::Simple, extent };
    let fake = drilled(&shape);
    one(&fake, shape).unwrap();
    let log = fake.log();
    let added = position(&log, "call datas.Add(33,0.00635)");
    let put = position(&log, "put data.BottomAngle=118");
    let read = position(&log, "get data.BottomAngle");
    assert!(added < put && put < read, "{log:?}");
}

#[test]
fn a_flat_bottom_puts_no_bottom_angle() {
    let fake = drilled(&finite(HoleKind::Simple));
    one(&fake, finite(HoleKind::Simple)).unwrap();
    assert_eq!(count(&fake, "put data."), 0, "{:?}", fake.log());
}

#[test]
fn hole_data_that_differs_is_an_error_before_any_profile_or_feature() {
    for (member, answer, said) in [
        ("CountersinkAngle", Value::Float(90.0), "CountersinkAngle is 90, asked 82"),
        ("HoleDiameter", Value::Float(0.01), "HoleDiameter is 0.01, asked 0.00635"),
        ("HoleType", Value::Int(33), "HoleType is 33, asked 35"),
    ] {
        let mut fake = drilled(&through(countersink()));
        fake.val("data", member, answer);
        let cause = cause(one(&fake, through(countersink())));
        assert!(cause.contains(said), "{cause}");
        assert!(cause.contains("no hole was added at this centre"), "{cause}");
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn hole_data_that_does_not_answer_is_an_error() {
    let mut fake = drilled(&through(counterbore()));
    fake.unset("data", "CounterboreDepth");
    let cause = cause(one(&fake, through(counterbore())));
    assert!(cause.contains("CounterboreDepth is not answered, asked 0.003175"), "{cause}");
}

#[test]
fn a_finite_hole_sends_the_profile_the_side_the_depth_and_its_data() {
    for (side, constant) in [(Side::Right, 2), (Side::Left, 1)] {
        let fake = drilled(&finite(HoleKind::Simple));
        let mut wanted = spec(&[OFF_AXES], finite(HoleKind::Simple));
        wanted.side = side;
        place(&fake, &mut parted(&fake), &wanted).unwrap();
        let log = fake.log();
        let item = position(&log, "call models.Item(1)");
        let collection = position(&log, "get model.Holes");
        let sent = position(&log, &format!("call holes.AddFinite(profile,{constant},0.0254,data)"));
        assert!(item < collection && collection < sent, "{log:?}");
    }
}

#[test]
fn a_through_all_hole_sends_no_depth_and_reads_none() {
    let fake = drilled(&through(HoleKind::Simple));
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    position(&fake.log(), "call holes.AddThroughAll(profile,2,data)");
    assert_eq!(count(&fake, "get hole.Depth"), 0, "{:?}", fake.log());
    assert_eq!(done.holes[0].depth, None);
}

#[test]
fn a_finite_hole_reads_its_depth_and_name() {
    let fake = drilled(&finite(counterbore()));
    let done = one(&fake, finite(counterbore())).unwrap();
    let made = &done.holes[0];
    assert_eq!((made.depth, made.name.as_deref()), (Some(IN), Some("Hole_1")));
    assert_eq!(made.status, Some(FeatureStatus::Ok));
    assert_eq!(done.plane_name.as_deref(), Some("Side"));
}

#[test]
fn each_centre_gets_its_own_hole_data_profile_and_feature() {
    let fake = drilled(&through(HoleKind::Simple));
    let wanted = spec(&[OFF_AXES, (-OFFSET, OFFSET)], through(HoleKind::Simple));
    let done = place(&fake, &mut parted(&fake), &wanted).unwrap();
    assert_eq!(done.holes.len(), 2);
    for prefix in [
        "call datas.Add(",
        "call sets.Add",
        "call profiles.Add(",
        "call centres.Add(",
        "call profile.End(1)",
        "call holes.AddThroughAll(",
        "put profile.Visible=false",
    ] {
        assert_eq!(count(&fake, prefix), 2, "{prefix}: {:?}", fake.log());
    }
    position(&fake.log(), "call centres.Add(-0.0127,0.0127)");
    assert_eq!(count(&fake, "call view.Fit"), 1);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_centre_is_located_by_two_driving_dimensions_from_the_base_axes() {
    let fake = drilled(&through(HoleKind::Simple));
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    let log = fake.log();
    let centre = position(&log, "call centres.Add(0.0127,0.0127)");
    let (x, y) = (position(&log, DIM_X), position(&log, DIM_Y));
    let ended = position(&log, "call profile.End(1)");
    assert!(centre < x && x < y && y < ended, "{log:?}");
    assert_eq!(count(&fake, "put dist.MeasurementAxisDirection=true"), 2, "{log:?}");
    assert_eq!(count(&fake, "put dist.Constraint=true"), 2, "{log:?}");
    let driven = Located::Driven { variable: Some("V1".to_owned()), value: Some(OFFSET) };
    assert_eq!((&done.holes[0].x, &done.holes[0].y), (&driven, &driven));
}

#[test]
fn a_coordinate_on_an_axis_gets_no_dimension() {
    let driven = Located::Driven { variable: Some("V1".to_owned()), value: Some(OFFSET) };
    for (centre, x, y, dimensions) in [
        ((OFFSET, 0.0), driven.clone(), Located::OnAxis, 1),
        ((0.0, -OFFSET), Located::OnAxis, driven, 1),
        ((0.0, 0.0), Located::OnAxis, Located::OnAxis, 0),
    ] {
        let fake = drilled(&through(HoleKind::Simple));
        let wanted = spec(&[centre], through(HoleKind::Simple));
        let done = place(&fake, &mut parted(&fake), &wanted).unwrap();
        assert_eq!((&done.holes[0].x, &done.holes[0].y), (&x, &y), "{centre:?}");
        assert_eq!(count(&fake, "call dims.Add"), dimensions, "{centre:?}");
        // With nothing to measure from, the base planes are not even projected.
        let projected = count(&fake, "call profile.ProjectRefPlane(");
        assert_eq!(projected, if dimensions == 0 { 0 } else { 2 }, "{centre:?}");
    }
}

#[test]
fn a_dimension_that_measures_something_else_is_removed_and_the_hole_stays() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.val("dist", "Value", Value::Float(0.001));
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    let Located::NotDriven(why) = &done.holes[0].x else { panic!("{:?}", done.holes[0].x) };
    assert!(why.contains("it measured 0.001 m, not the centre's 0.0127 m"), "{why}");
    assert!(why.contains("removed again"), "{why}");
    assert_eq!(count(&fake, "call dist.Delete"), 2, "{:?}", fake.log());
    assert_eq!(count(&fake, "put dist.Constraint"), 0, "{:?}", fake.log());
    assert_eq!(done.holes[0].name.as_deref(), Some("Hole_1"));
}

#[test]
fn a_refused_dimension_is_recorded_and_the_hole_stays() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.fail("dims", "AddDistanceBetweenObjects", refused);
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    let Located::NotDriven(why) = &done.holes[0].y else { panic!("{:?}", done.holes[0].y) };
    assert!(why.starts_with("Dimensions.AddDistanceBetweenObjects failed"), "{why}");
    assert_eq!(count(&fake, "call holes.AddThroughAll("), 1);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn the_profile_ends_before_the_hole_and_is_hidden_after_it_and_the_window_framed() {
    let fake = drilled(&through(HoleKind::Simple));
    one(&fake, through(HoleKind::Simple)).unwrap();
    let log = fake.log();
    let ended = position(&log, "call profile.End(1)");
    let sent = position(&log, "call holes.AddThroughAll(profile,2,data)");
    let hidden = position(&log, "put profile.Visible=false");
    let fitted = position(&log, "call view.Fit");
    assert!(ended < sent && sent < hidden && hidden < fitted, "{log:?}");
}

#[test]
fn a_refused_view_or_visibility_does_not_fail_the_hole() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.refuse_put("profile", "Visible");
    fake.fail("view", "ApplyNamedView(iso)", refused);
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    assert_eq!(done.holes.len(), 1);
}

#[test]
fn the_volume_is_read_before_and_after_and_only_the_document_stays_live() {
    let fake = drilled(&through(HoleKind::Simple));
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    assert_eq!((done.volume_before, done.volume()), (Some(BEFORE), Some(AFTER)));
    assert!((done.removed_by(0).unwrap() - (BEFORE - AFTER)).abs() < 1e-18);
    assert_eq!(done.shells, Some(1));
    let log = fake.log();
    let read = position(&log, "get body.Volume");
    let sent = position(&log, "call holes.AddThroughAll(profile,2,data)");
    assert!(read < sent, "{log:?}");
    assert_eq!(count(&fake, "get body.Volume"), 2, "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_failed_hole_is_deleted_with_its_profile_set_and_the_error_names_the_causes() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.val("hole", "Status", Value::Int(STATUS_FAILED));
    let cause = cause(one(&fake, through(HoleKind::Simple)));
    for said in [
        "the hole at centre 1 of 1 (0.5 in, 0.5 in) removed no material",
        "so the feature and its profile were deleted again",
        "the centre is off the part",
        "it went to the right side; try the other `side`",
        "a counterbore or countersink too wide or too deep",
        "No hole of this call was added",
    ] {
        assert!(cause.contains(said), "{said}: {cause}");
    }
    let log = fake.log();
    let hole = position(&log, "call hole.Delete");
    let set = position(&log, "call set.Delete");
    assert!(hole < set, "{log:?}");
    assert_eq!(count(&fake, "put profile.Visible"), 0, "{log:?}");
    assert_eq!(count(&fake, "call view.Fit"), 1, "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_failure_at_a_later_centre_names_the_holes_that_were_added_and_stay() {
    let mut fake = drilled(&through(HoleKind::Simple));
    // Once the first hole's name was read, the next hole comes out failed.
    fake.effect(("hole", "Name"), ("hole", "Status"), Value::Int(STATUS_FAILED));
    let wanted = spec(&[OFF_AXES, (-OFFSET, OFFSET)], through(HoleKind::Simple));
    let cause = cause(place(&fake, &mut parted(&fake), &wanted));
    assert!(cause.contains("the hole at centre 2 of 2 (-0.5 in, 0.5 in)"), "{cause}");
    let stay = "The first 1 centre(s) of this call got their holes, which stay: Hole_1";
    assert!(cause.contains(stay), "{cause}");
    assert_eq!(count(&fake, "call hole.Delete"), 1, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_delete_that_is_refused_is_said_in_the_error() {
    for (object, said) in [
        ("hole", "the failed hole stays in the feature list (Hole.Delete failed"),
        ("set", "its profile stays in the document (ProfileSet.Delete failed"),
    ] {
        let mut fake = drilled(&through(HoleKind::Simple));
        fake.val("hole", "Status", Value::Int(STATUS_FAILED));
        fake.fail(object, "Delete", refused);
        let cause = cause(one(&fake, through(HoleKind::Simple)));
        assert!(cause.contains("deleting it did not fully work"), "{cause}");
        assert!(cause.contains(said), "{cause}");
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_hole_whose_status_is_not_failed_is_kept_with_its_status() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.val("hole", "Status", Value::Int(STATUS_WARNED));
    let done = one(&fake, through(HoleKind::Simple)).unwrap();
    assert_eq!(done.holes[0].status, Some(FeatureStatus::Warned));
    assert_eq!(count(&fake, "call hole.Delete"), 0, "{:?}", fake.log());
}

#[test]
fn a_refused_add_deletes_the_unfinished_profile_and_fails() {
    let mut fake = drilled(&finite(HoleKind::Simple));
    fake.fail("holes", "AddFinite", refused);
    let cause = cause(one(&fake, finite(HoleKind::Simple)));
    assert!(cause.starts_with("Holes.AddFinite failed"), "{cause}");
    assert!(cause.contains("the unfinished profile of this centre was deleted again"), "{cause}");
    assert!(cause.ends_with("No hole of this call was added"), "{cause}");
    assert_eq!(count(&fake, "call set.Delete"), 1, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_profile_that_does_not_end_valid_is_deleted_and_gets_no_hole() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.val("profile", "End", Value::Int(3));
    let cause = cause(one(&fake, through(HoleKind::Simple)));
    assert!(cause.starts_with("Profile.End answered 3"), "{cause}");
    assert_eq!(count(&fake, "call set.Delete"), 1, "{:?}", fake.log());
    assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
}

#[test]
fn a_part_without_a_body_is_refused_before_anything_changes() {
    let mut empty = drilled(&through(HoleKind::Simple));
    empty.val("models", "Count", Value::Int(0));
    let err = one(&empty, through(HoleKind::Simple)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("se_extrude or se_revolve first"), "{err}");
    assert!(!changed(&empty), "{:?}", empty.log());
    assert_eq!(empty.live_names(), ["doc"]);

    // A model whose body has no volume is no body either.
    let mut hollow = drilled(&through(HoleKind::Simple));
    hollow.val("body", "Volume", Value::Float(0.0));
    let err = one(&hollow, through(HoleKind::Simple)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert_eq!(count(&hollow, "call datas.Add("), 0, "{:?}", hollow.log());
}

#[test]
fn a_plane_the_document_lacks_is_not_found_and_nothing_is_added() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.val("planes", "Count", Value::Int(2));
    let err = one(&fake, through(HoleKind::Simple)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("reference plane 3 (the document has 2)"), "{err}");
    assert_eq!(count(&fake, "call datas.Add("), 0, "{:?}", fake.log());
    assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_timeout_keeps_the_registry_and_sends_nothing_more() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.fail("holes", "AddThroughAll", timeout);
    let mut registry = parted(&fake);
    let wanted = spec(&[OFF_AXES], through(HoleKind::Simple));
    let err = place(&fake, &mut registry, &wanted).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout);
    assert_eq!(registry.view().documents, [DOC]);
    let log = fake.log();
    assert_eq!(log.last().map(String::as_str), Some("call holes.AddThroughAll(profile,2,data)"));
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_disconnect_clears_the_registry_and_leaves_no_live_handle() {
    let mut fake = drilled(&through(HoleKind::Simple));
    fake.fail("holes", "AddThroughAll", disconnected);
    let mut registry = parted(&fake);
    let wanted = spec(&[OFF_AXES], through(HoleKind::Simple));
    assert_eq!(place(&fake, &mut registry, &wanted).unwrap_err().kind(), ErrorKind::Disconnected);
    assert!(registry.view().documents.is_empty());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}
