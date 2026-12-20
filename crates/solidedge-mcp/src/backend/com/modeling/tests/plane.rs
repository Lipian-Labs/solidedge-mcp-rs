// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_plane` against the scripted double: the add call (the parent, the distance without its
//! sign, the side, the two pivot arguments left out and `local` false), the read-backs, the
//! name put, the plane that reads back wrong and is deleted again, a plane on a plane, a
//! sketch on a made plane, and what the registry keeps and forgets. Names and numbers are
//! invented, except the constants the code under test sends or compares.

use se_com::automation::Value;

use super::fake::{Fake, missing, refused, timeout};
use super::{DOC, STATUS_OK, model, ring, step};
use crate::backend::com::modeling::registry::forget_all;
use crate::backend::com::modeling::{Registry, part_new, plane, sketch};
use crate::backend::modeling::plane::{
    MAX_PLANES, PLANE_ADDED, PLANE_MAY_BE_ADDED, PlaneDone, PlaneId, PlaneParent, PlaneSite,
    PlaneSpec,
};
use crate::backend::modeling::{DocId, SketchId, Units};
use crate::backend::{BackendError, ErrorKind};

/// The status number of a failed feature.
const STATUS_FAILED: i64 = 1_216_476_311;
/// The name Solid Edge gives the scripted plane.
const SYSTEM_NAME: &str = "RefPlane_4";

/// The scripted model with a `RefPlanes` collection that adds the plane `made`: global, with
/// an OK status, named [`SYSTEM_NAME`], counted once added, and deletable.
fn with_planes() -> Fake {
    let mut f = model();
    f.obj("planes", "AddParallelByDistance", "made");
    f.effect(("planes", "AddParallelByDistance"), ("planes", "Count"), Value::Int(4));
    f.val("made", "Name", Value::Str(SYSTEM_NAME.to_owned()));
    f.val("made", "Status", Value::Int(STATUS_OK));
    f.val("made", "Global", Value::Bool(true));
    f.val("made", "Delete", Value::Empty);
    f
}

/// A registry holding `doc-1`; the log starts empty.
fn with_part(fake: &Fake) -> Registry {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    registry
}

/// A plane `offset` millimetres from base plane `base` of `doc-1`.
fn offset_from(base: u8, offset: f64) -> PlaneSpec {
    let site = PlaneSite::of_base(base).unwrap();
    PlaneSpec::new(DOC, site, (offset, Units::Millimetre)).unwrap()
}

/// A plane `offset` millimetres from the made plane `id`, which is parallel to base plane 3.
fn offset_from_made(id: PlaneId, offset: f64) -> PlaneSpec {
    let site = PlaneSite { parent: PlaneParent::Made(id), base: Some(3) };
    PlaneSpec::new(DOC, site, (offset, Units::Millimetre)).unwrap()
}

fn add(fake: &Fake, registry: &mut Registry, spec: &PlaneSpec) -> Result<PlaneDone, BackendError> {
    step(fake, registry, |r, g| plane(r, g, spec))
}

/// The add call as logged: `parent`, the distance `spec` asks without its sign, the side, the
/// pivot and its origin left out, and `local` false.
fn add_line(parent: &str, spec: &PlaneSpec, side: i64) -> String {
    let (distance, left_out) = (spec.amount(), format!("{:?}", Value::MISSING));
    assert!(distance > 0.0, "{distance}");
    format!(
        "call planes.AddParallelByDistance({parent},{distance},{side},{left_out},{left_out},false)"
    )
}

#[test]
fn the_add_sends_the_absolute_distance_the_side_of_the_sign_and_local_false() {
    for (offset, side) in [(50.0, 2), (-50.0, 1)] {
        let fake = with_planes();
        let mut registry = with_part(&fake);
        let spec = offset_from(1, offset);
        assert!((spec.amount() - 0.05).abs() < 1e-12, "{}", spec.amount());
        let done = add(&fake, &mut registry, &spec).unwrap();
        assert_eq!(
            fake.log(),
            [
                "get doc.RefPlanes".to_owned(),
                "get planes.Count".to_owned(),
                "call planes.Item(1)".to_owned(),
                add_line("plane1", &spec, side),
                "get made.Name".to_owned(),
                "get made.Status".to_owned(),
                "get made.Global".to_owned(),
                "get planes.Count".to_owned(),
            ],
            "{offset}"
        );
        assert_eq!(done.id, Some(PlaneId(1)));
        assert_eq!(done.made_name.as_deref(), Some(SYSTEM_NAME));
        assert_eq!(done.name.as_deref(), Some(SYSTEM_NAME));
        assert_eq!((done.status, done.global), (Some(STATUS_OK), Some(true)));
        assert_eq!((done.count_before, done.count_after), (Some(3), Some(4)));
        assert_eq!((done.name_refused, done.removal, done.normal), (None, None, None));
    }
}

#[test]
fn the_left_out_arguments_are_the_missing_marker() {
    let line = add_line("plane1", &offset_from(1, 50.0), 2);
    assert!(line.contains(",2,Error(-2147352572),Error(-2147352572),false)"), "{line}");
}

#[test]
fn a_good_plane_is_registered_with_its_base_and_only_its_handle_is_kept() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(2, 50.0)).unwrap();
    let planes = registry.made_planes();
    assert_eq!(planes.len(), 1);
    assert_eq!((planes[0].id, planes[0].document, planes[0].base), (PlaneId(1), DOC, Some(2)));
    assert_eq!(fake.live_names(), ["doc", "made"]);
}

#[test]
fn a_name_is_put_after_the_read_backs_and_read_again() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    let spec = offset_from(1, 50.0).named(Some("Top of post")).unwrap();
    let done = add(&fake, &mut registry, &spec).unwrap();
    let log = fake.log();
    let tail: Vec<&str> = log.iter().rev().take(3).rev().map(String::as_str).collect();
    assert_eq!(tail, ["get planes.Count", "put made.Name=Top of post", "get made.Name"]);
    assert_eq!(done.made_name.as_deref(), Some(SYSTEM_NAME));
    assert_eq!(done.name.as_deref(), Some("Top of post"));
    assert_eq!((done.id, done.name_refused), (Some(PlaneId(1)), None));
}

#[test]
fn a_refused_name_keeps_the_plane_registered_and_is_told() {
    let mut fake = with_planes();
    fake.refuse_put("made", "Name");
    let mut registry = with_part(&fake);
    let spec = offset_from(1, 50.0).named(Some("Top of post")).unwrap();
    let done = add(&fake, &mut registry, &spec).unwrap();
    assert_eq!(done.id, Some(PlaneId(1)));
    assert_eq!(done.name.as_deref(), Some(SYSTEM_NAME));
    let why = done.name_refused.unwrap();
    assert!(why.starts_with("RefPlane.Name (put) failed"), "{why}");
    assert_eq!(registry.made_planes().len(), 1);
    assert_eq!(fake.live_names(), ["doc", "made"]);
}

#[test]
fn a_plane_that_reads_back_wrong_is_deleted_again_and_not_registered() {
    let not_global: fn(&mut Fake) = |f| f.val("made", "Global", Value::Bool(false));
    let failed: fn(&mut Fake) = |f| f.val("made", "Status", Value::Int(STATUS_FAILED));
    let no_global: fn(&mut Fake) = |f| f.unset("made", "Global");
    let no_status: fn(&mut Fake) = |f| f.fail("made", "Status", missing);
    for (label, script) in [
        ("not global", not_global),
        ("failed", failed),
        ("global not answered", no_global),
        ("status not answered", no_status),
    ] {
        let mut fake = with_planes();
        script(&mut fake);
        let mut registry = with_part(&fake);
        let spec = offset_from(1, 50.0).named(Some("Top of post")).unwrap();
        let done = add(&fake, &mut registry, &spec).unwrap();
        assert_eq!((done.id, done.removal.clone()), (None, Some(Ok(()))), "{label}");
        assert!(!done.reads_good(), "{label}");
        let log = fake.log();
        assert_eq!(log.last().map(String::as_str), Some("call made.Delete"), "{label}");
        assert!(!log.iter().any(|l| l.starts_with("put ")), "{label}: {log:?}");
        assert!(registry.made_planes().is_empty(), "{label}");
        assert_eq!(fake.live_names(), ["doc"], "{label}");
    }
}

#[test]
fn a_wrong_plane_that_cannot_be_deleted_says_why() {
    let mut fake = with_planes();
    fake.val("made", "Global", Value::Bool(false));
    fake.fail("made", "Delete", refused);
    let mut registry = with_part(&fake);
    let done = add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap();
    let Some(Err(why)) = &done.removal else { panic!("{done:?}") };
    assert!(why.starts_with("RefPlane.Delete failed"), "{why}");
    assert_eq!(done.id, None);
    assert!(registry.made_planes().is_empty());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_plane_on_a_made_plane_passes_the_kept_plane_and_fetches_no_base_plane() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(3, 50.0)).unwrap();
    fake.clear_log();
    let spec = offset_from_made(PlaneId(1), -5.0);
    let done = add(&fake, &mut registry, &spec).unwrap();
    assert_eq!(done.id, Some(PlaneId(2)));
    let log = fake.log();
    assert!(log.contains(&add_line("made", &spec, 1)), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("call planes.Item")), "{log:?}");
    let bases: Vec<(PlaneId, Option<u8>)> =
        registry.made_planes().iter().map(|p| (p.id, p.base)).collect();
    assert_eq!(bases, [(PlaneId(1), Some(3)), (PlaneId(2), Some(3))]);
    // The parent stays with the registry: both planes and the document are still live.
    assert_eq!(fake.live_names(), ["doc", "made", "made"]);
}

#[test]
fn an_unknown_plane_or_document_sends_nothing() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    let err = add(&fake, &mut registry, &offset_from_made(PlaneId(9), 5.0)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("plane plane-9"), "{err}");
    let site = PlaneSite::of_base(1).unwrap();
    let elsewhere = PlaneSpec::new(DocId(7), site, (5.0, Units::Millimetre)).unwrap();
    let err = add(&fake, &mut registry, &elsewhere).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    let on_unknown = ring(DOC, false).on_made(PlaneId(9));
    let err = step(&fake, &mut registry, |r, g| sketch(r, g, &on_unknown)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(fake.log().is_empty(), "{:?}", fake.log());
}

#[test]
fn a_sketch_on_a_made_plane_adds_its_profile_there_and_keeps_the_plane() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(3, 50.0)).unwrap();
    fake.clear_log();
    let spec = ring(DOC, false).on_made(PlaneId(1));
    let done = step(&fake, &mut registry, |r, g| sketch(r, g, &spec)).unwrap();
    assert_eq!(done.id, Some(SketchId(1)));
    assert_eq!(done.plane_name.as_deref(), Some(SYSTEM_NAME));
    let log = fake.log();
    assert!(log.contains(&"call profiles.Add(made)".to_owned()), "{log:?}");
    assert!(log.contains(&"get made.Name".to_owned()), "{log:?}");
    assert!(!log.contains(&"call planes.Item(3)".to_owned()), "{log:?}");
    // The base axes are those of base plane 3: the other two base planes projected.
    for other in ["plane1", "plane2"] {
        let projected = format!("call profile.ProjectRefPlane({other})");
        assert!(log.contains(&projected), "{projected}: {log:?}");
    }
    let sections = registry.sections();
    assert_eq!((sections[0].id, sections[0].plane), (SketchId(1), 3));
    assert_eq!(fake.live_names(), ["doc", "made", "profile"]);
}

#[test]
fn a_timeout_of_the_add_or_of_a_read_after_it_says_the_plane_may_be_there() {
    let add_late: fn(&mut Fake) = |f| f.fail("planes", "AddParallelByDistance", timeout);
    let read_late: fn(&mut Fake) = |f| f.fail("made", "Status", timeout);
    for (script, note) in [(add_late, PLANE_MAY_BE_ADDED), (read_late, PLANE_ADDED)] {
        let mut fake = with_planes();
        script(&mut fake);
        let mut registry = with_part(&fake);
        let err = add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Timeout, "{err}");
        assert!(err.to_string().contains(note), "{err}");
        assert!(registry.made_planes().is_empty());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_refused_add_changes_nothing_and_carries_no_note() {
    let mut fake = with_planes();
    fake.fail("planes", "AddParallelByDistance", refused);
    let mut registry = with_part(&fake);
    let err = add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    let text = err.to_string();
    assert!(text.contains("RefPlanes.AddParallelByDistance failed"), "{text}");
    assert!(!text.contains("may be in the document"), "{text}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn the_plane_cap_refuses_before_anything_is_added() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    for _ in 0..MAX_PLANES {
        add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap();
    }
    fake.clear_log();
    let err = add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("already holds 64 planes"), "{err}");
    assert_eq!(fake.log(), ["get doc.Name"], "only the check for documents closed by hand");
    assert_eq!(registry.made_planes().len(), MAX_PLANES);
}

#[test]
fn closing_a_document_or_losing_the_connection_forgets_its_planes() {
    let fake = with_planes();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap();
    add(&fake, &mut registry, &offset_from(2, -50.0)).unwrap();
    let handles = registry.remove_doc(DOC);
    assert_eq!(handles.len(), 3, "the document and its two planes: {handles:?}");
    assert!(registry.made_planes().is_empty());
    assert!(registry.remove_doc(DOC).is_empty());

    let fake = with_planes();
    let mut registry = with_part(&fake);
    add(&fake, &mut registry, &offset_from(1, 50.0)).unwrap();
    let mut leftover = Vec::new();
    forget_all(&fake, &mut registry, &mut leftover);
    assert!(leftover.is_empty() && registry.made_planes().is_empty());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
    // Ids are never reused.
    step(&fake, &mut registry, part_new).unwrap();
    let spec = PlaneSpec::new(DocId(2), PlaneSite::of_base(1).unwrap(), (5.0, Units::Millimetre));
    let done = add(&fake, &mut registry, &spec.unwrap()).unwrap();
    assert_eq!(done.id, Some(PlaneId(2)));
}

mod angled;
