// SPDX-License-Identifier: MIT OR Apache-2.0
//! Angled planes against the scripted double: the angled add (the parent, the angle in radians
//! without its sign, the side, the pivot plane, the pivot origin and `local` false), the base
//! planes fetched for it and released, a made plane as pivot, the normal read back, a plane
//! that reads back wrong, and a sketch on an angled plane. Names and numbers are invented,
//! except the constants the code under test sends or compares.

use se_com::automation::Value;

use super::super::fake::{Fake, missing, timeout};
use super::super::{DIAMETER, DOC, inch, step};
use super::{STATUS_FAILED, add, offset_from, with_part, with_planes};
use crate::backend::ErrorKind;
use crate::backend::com::modeling::sketch;
use crate::backend::modeling::plane::{PlaneId, PlaneParent, PlaneSite, PlaneSpec};
use crate::backend::modeling::{Element, SketchId, SketchSpec};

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

#[test]
fn a_sketch_on_an_angled_plane_adds_nothing_to_the_base_axes_and_is_no_section() {
    let fake = with_angled();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &angled(30.0, PlaneSite::of_base(2).unwrap())).unwrap();
    fake.clear_log();
    let circle = Element::Circle { centre: inch(0.5, 0.5), radius: DIAMETER / 2.0 };
    let spec = SketchSpec::on_angled(DOC, PlaneId(1), (vec![circle], None)).unwrap();
    let done = step(&fake, &mut registry, |r, g| sketch(r, g, &spec)).unwrap();
    assert_eq!(done.id, Some(SketchId(1)));
    let log = fake.log();
    assert!(log.contains(&"call profiles.Add(made)".to_owned()), "{log:?}");
    assert!(log.contains(&"call dims.AddCircularDiameter(circle)".to_owned()), "{log:?}");
    for absent in ["ProjectRefPlane", "AddDistanceBetweenObjects", "AddPointOn", "planes.Item"] {
        assert!(!log.iter().any(|l| l.contains(absent)), "{absent}: {log:?}");
    }
    assert_eq!(done.constraints.free.len(), 2, "{:?}", done.constraints.free);
    assert!(done.constraints.free.iter().all(|f| f.contains("base axes are not known")));
    assert!(registry.sections().is_empty(), "{:?}", registry.sections());
    assert_eq!(fake.live_names(), ["doc", "made", "profile"]);
}
