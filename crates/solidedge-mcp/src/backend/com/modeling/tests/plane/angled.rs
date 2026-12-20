// SPDX-License-Identifier: MIT OR Apache-2.0
//! Angled planes against the scripted double: the angled add (the parent, the angle in radians
//! without its sign, the side, the pivot plane, the pivot origin and `local` false), the base
//! planes fetched for it and released, a made plane as pivot, the normal read back, a plane
//! that reads back wrong, and a sketch on an angled plane: its two fixed construction lines,
//! what happens when Solid Edge refuses one of their steps, and its frame read back. Names and
//! numbers are invented, except the constants the code under test sends or compares.

use se_com::automation::Value;

use super::super::fake::{Fake, disconnected, missing, refused, timeout};
use super::super::{DIAMETER, DOC, inch, step};
use super::{STATUS_FAILED, add, offset_from, with_part, with_planes};
use crate::backend::com::modeling::{Registry, sketch};
use crate::backend::modeling::plane::{PlaneId, PlaneParent, PlaneSite, PlaneSpec, SketchFrame};
use crate::backend::modeling::{Element, SketchDone, SketchId, SketchSpec};
use crate::backend::{BackendError, ErrorKind};

/// The normal the scripted angled plane reads back.
const NORMAL: [f64; 3] = [0.5, 0.0, 0.866];

/// The scripted model of `with_planes` whose `RefPlanes` also adds the angled plane `made`,
/// which answers [`NORMAL`].
fn with_angled() -> Fake {
    let mut f = with_planes();
    f.obj("planes", "AddAngularByAngle", "made");
    f.effect(("planes", "AddAngularByAngle"), ("planes", "Count"), Value::Int(4));
    let normal = NORMAL.iter().map(|n| Value::Float(*n)).collect();
    f.val("made", "GetNormal", Value::Array(vec![Value::Array(normal)]));
    f
}

/// A plane `degrees` from base plane 1 of `doc-1` about its line with `pivot`.
fn angled(degrees: f64, pivot: PlaneSite) -> PlaneSpec {
    PlaneSpec::angled(DOC, PlaneSite::of_base(1).unwrap(), (degrees, pivot)).unwrap()
}

/// The radians of `degrees`, worked out here and not taken from the spec under test.
fn radians(degrees: f64) -> f64 {
    degrees.to_radians()
}

/// The angled add as logged: `parent`, the angle in `radians` without its sign, `side`,
/// `pivot`, the pivot origin and `local` false.
fn angular_line(parent: &str, radians: f64, (side, pivot): (i64, &str)) -> String {
    format!("call planes.AddAngularByAngle({parent},{radians},{side},{pivot},4,false)")
}

#[test]
fn the_angled_add_sends_both_base_planes_the_radians_the_side_and_reads_the_normal() {
    for (degrees, side) in [(30.0, 2), (-30.0, 1)] {
        let fake = with_angled();
        let mut registry = with_part(&fake);
        let spec = angled(degrees, PlaneSite::of_base(2).unwrap());
        let done = add(&fake, &mut registry, &spec).unwrap();
        assert_eq!(
            fake.log(),
            [
                "get doc.RefPlanes".to_owned(),
                "get planes.Count".to_owned(),
                "call planes.Item(1)".to_owned(),
                "call planes.Item(2)".to_owned(),
                angular_line("plane1", radians(30.0), (side, "plane2")),
                "get made.Name".to_owned(),
                "get made.Status".to_owned(),
                "get made.Global".to_owned(),
                "get planes.Count".to_owned(),
                "call_by_ref made.GetNormal(byref F64[])".to_owned(),
            ],
            "{degrees}"
        );
        assert_eq!((done.id, done.normal), (Some(PlaneId(1)), Some(NORMAL)));
        assert_eq!((done.count_before, done.count_after), (Some(3), Some(4)));
        let planes = registry.made_planes();
        assert_eq!((planes[0].id, planes[0].base), (PlaneId(1), None), "parallel to none");
        // Both base planes were released; only the new plane is kept.
        assert_eq!(fake.live_names(), ["doc", "made"]);
    }
}

#[test]
fn a_made_plane_as_pivot_is_the_kept_plane_and_only_the_parent_is_fetched() {
    let fake = with_angled();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(2, 10.0)).unwrap();
    fake.clear_log();
    let pivot = PlaneSite::made(PlaneId(1), DOC, &registry.made_planes()).unwrap();
    let spec = angled(30.0, pivot);
    let done = add(&fake, &mut registry, &spec).unwrap();
    assert_eq!(done.id, Some(PlaneId(2)));
    let log = fake.log();
    assert!(log.contains(&angular_line("plane1", radians(30.0), (2, "made"))), "{log:?}");
    assert!(!log.contains(&"call planes.Item(2)".to_owned()), "{log:?}");
    assert_eq!(fake.live_names(), ["doc", "made", "made"]);
}

#[test]
fn a_made_plane_as_parent_is_the_kept_plane_and_only_the_pivot_is_fetched() {
    let fake = with_angled();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(1, 10.0)).unwrap();
    fake.clear_log();
    let parent = PlaneSite::made(PlaneId(1), DOC, &registry.made_planes()).unwrap();
    let spec = PlaneSpec::angled(DOC, parent, (45.0, PlaneSite::of_base(3).unwrap())).unwrap();
    assert_eq!(spec.from, PlaneParent::Made(PlaneId(1)));
    add(&fake, &mut registry, &spec).unwrap();
    let log = fake.log();
    assert!(log.contains(&angular_line("made", radians(45.0), (2, "plane3"))), "{log:?}");
    assert!(!log.contains(&"call planes.Item(1)".to_owned()), "{log:?}");
}

#[test]
fn an_angled_plane_that_reads_back_wrong_is_deleted_and_its_normal_is_not_read() {
    let mut fake = with_angled();
    fake.val("made", "Status", Value::Int(STATUS_FAILED));
    let mut registry = with_part(&fake);
    let done = add(&fake, &mut registry, &angled(30.0, PlaneSite::of_base(2).unwrap())).unwrap();
    assert_eq!((done.id, done.removal.clone(), done.normal), (None, Some(Ok(())), None));
    let log = fake.log();
    assert_eq!(log.last().map(String::as_str), Some("call made.Delete"));
    assert!(!log.iter().any(|l| l.contains("GetNormal")), "{log:?}");
    assert!(registry.made_planes().is_empty());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_refused_or_late_normal_leaves_it_unknown_and_the_plane_registered_and_named() {
    let mut fake = with_angled();
    fake.fail("made", "GetNormal", missing);
    let mut registry = with_part(&fake);
    let done = add(&fake, &mut registry, &angled(30.0, PlaneSite::of_base(2).unwrap())).unwrap();
    assert_eq!((done.id, done.normal), (Some(PlaneId(1)), None));

    let mut fake = with_angled();
    fake.fail("made", "GetNormal", timeout);
    let mut registry = with_part(&fake);
    let spec = angled(30.0, PlaneSite::of_base(2).unwrap()).named(Some("Tilt")).unwrap();
    let done = add(&fake, &mut registry, &spec).unwrap();
    assert_eq!((done.id, done.normal), (Some(PlaneId(1)), None));
    assert_eq!(registry.made_planes().len(), 1);
    // The name is put before the normal is read, so a late normal costs nothing.
    let log = fake.log();
    let at = |line: &str| log.iter().position(|l| l.contains(line));
    assert!(at("put made.Name") < at("made.GetNormal"), "{log:?}");
    assert!(at("put made.Name").is_some(), "{log:?}");
}

#[test]
fn an_unknown_pivot_sends_nothing() {
    let fake = with_angled();
    let mut registry = with_part(&fake);
    let unknown = PlaneSite { parent: PlaneParent::Made(PlaneId(9)), base: Some(2) };
    let err = add(&fake, &mut registry, &angled(30.0, unknown)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("plane plane-9"), "{err}");
    assert!(fake.log().is_empty(), "{:?}", fake.log());
}

/// Where the scripted profile puts the sketch points (0, 0), (1, 0) and (0, 1), in metres.
const ORIGIN: [f64; 3] = [0.5, 0.0, 0.25];
const ALONG_X: [f64; 3] = [0.5, -1.0, 0.25];
const ALONG_Y: [f64; 3] = [1.0, 0.0, -0.25];
/// The three by-reference outputs of a convert, as logged.
const OUTPUTS: &str = "byref F64,byref F64,byref F64";
/// The construction lines as logged: from -0.05 to 0.05 m along the sketch's x, then its y.
const X_LINE: &str = "call lines.AddBy2Points(-0.05,0,0.05,0)";
const Y_LINE: &str = "call lines.AddBy2Points(0,-0.05,0,0.05)";

/// The convert of the sketch point `point` (`x,y`) as logged.
fn convert_line(point: &str) -> String {
    format!("call_by_ref profile.Convert2DCoordinate({point},{OUTPUTS})")
}

/// The member of the convert of `point`, as the double keys it.
fn convert_member(point: &str) -> String {
    format!("Convert2DCoordinate({point},{OUTPUTS})")
}

/// The scripted model of [`with_angled`] whose profile also draws the two construction lines
/// (`xline`, `yline`), makes them construction elements and fixes them, and converts the
/// sketch points (0, 0), (1, 0) and (0, 1) to [`ORIGIN`], [`ALONG_X`] and [`ALONG_Y`].
fn with_angled_sketch() -> Fake {
    let mut f = with_angled();
    f.obj("lines", "AddBy2Points(-0.05,0,0.05,0)", "xline");
    f.obj("lines", "AddBy2Points(0,-0.05,0,0.05)", "yline");
    f.val("profile", "ToggleConstruction", Value::Empty);
    f.obj("rels", "AddFix", "fix");
    for (point, at) in [("0,0", ORIGIN), ("1,0", ALONG_X), ("0,1", ALONG_Y)] {
        let outputs = at.iter().map(|v| Value::Float(*v)).collect();
        f.val("profile", &convert_member(point), Value::Array(outputs));
    }
    f
}

/// The circle of 1/4 in diameter centred at (1/2, 1/2) in, sketched on the plane 30 degrees
/// from base plane 1 about base plane 2 (`plane-1`); the log holds only the sketch.
fn sketch_on_angled(fake: &Fake) -> (Result<SketchDone, BackendError>, Registry) {
    let mut registry = with_part(fake);
    add(fake, &mut registry, &angled(30.0, PlaneSite::of_base(2).unwrap())).unwrap();
    fake.clear_log();
    let circle = Element::Circle { centre: inch(0.5, 0.5), radius: DIAMETER / 2.0 };
    let spec = SketchSpec::on_angled(DOC, PlaneId(1), (vec![circle], None)).unwrap();
    let done = step(fake, &mut registry, |r, g| sketch(r, g, &spec));
    (done, registry)
}

/// Whether every line of `expected` is in `log`, in that order.
fn in_order(log: &[String], expected: &[&str]) -> bool {
    let at: Vec<Option<usize>> =
        expected.iter().map(|e| log.iter().position(|l| l == e)).collect();
    at.iter().all(Option::is_some) && at.windows(2).all(|w| w[0] < w[1])
}

#[test]
fn a_sketch_on_an_angled_plane_is_located_against_two_fixed_construction_lines() {
    let fake = with_angled_sketch();
    let (done, registry) = sketch_on_angled(&fake);
    let done = done.unwrap();
    assert_eq!(done.id, Some(SketchId(1)));
    let log = fake.log();
    let expected = [
        "call profiles.Add(made)",
        "call circles.AddByCenterRadius(0.0127,0.0127,0.003175)",
        X_LINE,
        "call profile.ToggleConstruction(xline)",
        Y_LINE,
        "call profile.ToggleConstruction(yline)",
        "get profile.Relations2d",
        "call rels.AddFix(xline)",
        "call rels.AddFix(yline)",
        "call dims.AddCircularDiameter(circle)",
        "call dims.AddDistanceBetweenObjects(yline,0,0.0127,0,false,circle,0.0127,0.0127,0,true)",
        "call dims.AddDistanceBetweenObjects(xline,0.0127,0,0,false,circle,0.0127,0.0127,0,true)",
        "call profile.End(1)",
    ];
    assert!(in_order(&log, &expected), "{log:?}");
    for absent in ["ProjectRefPlane", "planes.Item"] {
        assert!(!log.iter().any(|l| l.contains(absent)), "{absent}: {log:?}");
    }
    let report = &done.constraints;
    assert_eq!(report.dimensions.len(), 3, "{report:?}");
    assert!(report.dimensions_refused.is_empty() && report.free.is_empty(), "{report:?}");
    assert_eq!((report.construction_axes, report.under_defined), (true, Some(false)));
    assert!(registry.sections().is_empty(), "{:?}", registry.sections());
    // The construction lines, the fix and the collections are released.
    assert_eq!(fake.live_names(), ["doc", "made", "profile"]);
}

#[test]
fn the_frame_is_read_last_with_three_converts() {
    let fake = with_angled_sketch();
    let done = sketch_on_angled(&fake).0.unwrap();
    let log = fake.log();
    let tail: Vec<String> = log.iter().rev().take(3).rev().cloned().collect();
    assert_eq!(tail, [convert_line("0,0"), convert_line("1,0"), convert_line("0,1")]);
    // Each direction is the converted point minus the origin.
    let frame = SketchFrame { origin: ORIGIN, x: [0.0, -1.0, 0.0], y: [0.5, 0.0, -0.5] };
    assert_eq!(done.frame, Some(frame));
}

#[test]
fn a_refused_construction_step_leaves_the_base_axes_open_and_says_why() {
    let fail_fix: fn(&mut Fake) = |f| f.fail("rels", "AddFix", refused);
    let fail_toggle: fn(&mut Fake) = |f| f.fail("profile", "ToggleConstruction", refused);
    for (script, cause, fixes) in [
        (fail_fix, "Relations2d.AddFix failed", 1),
        (fail_toggle, "Profile.ToggleConstruction failed", 0),
    ] {
        let mut fake = with_angled_sketch();
        script(&mut fake);
        let done = sketch_on_angled(&fake).0.unwrap();
        assert_eq!(done.id, Some(SketchId(1)), "{cause}");
        let log = fake.log();
        assert_eq!(log.iter().filter(|l| l.contains("AddFix")).count(), fixes, "{log:?}");
        assert!(!log.iter().any(|l| l.contains("AddDistanceBetweenObjects")), "{log:?}");
        let report = &done.constraints;
        assert!(!report.construction_axes, "{cause}");
        let opening = "construction lines along the sketch's x and y axes: ";
        assert!(report.free[0].starts_with(&format!("{opening}{cause}")), "{report:?}");
        let why = "(not added: the construction lines along the sketch's axes could not be made)";
        assert_eq!(
            report.free[1..],
            [
                format!("distance of element 1 from the base y axis {why}"),
                format!("distance of element 1 from the base x axis {why}"),
            ]
        );
        assert_eq!(fake.live_names(), ["doc", "made", "profile"], "{cause}");
    }
}

#[test]
fn a_late_construction_step_fails_the_sketch_and_deletes_its_profile_set() {
    let mut fake = with_angled_sketch();
    fake.fail("rels", "AddFix", timeout);
    let (done, registry) = sketch_on_angled(&fake);
    assert_eq!(done.unwrap_err().kind(), ErrorKind::Timeout);
    assert!(registry.view().sketches.is_empty());
    assert!(fake.log().contains(&"call set.Delete".to_owned()), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc", "made"]);
}

#[test]
fn a_frame_that_is_refused_or_not_three_numbers_is_unknown_and_the_sketch_stands() {
    let refuse_x: fn(&mut Fake) = |f| f.fail("profile", &convert_member("1,0"), refused);
    let one_number: fn(&mut Fake) =
        |f| f.val("profile", &convert_member("0,0"), Value::Array(vec![Value::Float(0.5)]));
    for script in [refuse_x, one_number] {
        let mut fake = with_angled_sketch();
        script(&mut fake);
        let (done, registry) = sketch_on_angled(&fake);
        let done = done.unwrap();
        assert_eq!((done.id, done.frame), (Some(SketchId(1)), None));
        assert_eq!(registry.view().sketches.len(), 1);
        assert!(!fake.log().contains(&convert_line("0,1")), "{:?}", fake.log());
    }
    let mut fake = with_angled_sketch();
    fake.fail("profile", &convert_member("0,0"), disconnected);
    let err = sketch_on_angled(&fake).0.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
}
