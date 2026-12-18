// SPDX-License-Identifier: MIT OR Apache-2.0
//! The cutouts against the scripted double: the members and arguments (metres, radians, plane
//! sides), through all, the volume read before and after, a missed cut, a part without a body,
//! the handles released on every path, and what the volumes say with an accurate and an
//! approximate reading.

use std::f64::consts::TAU;

use se_com::automation::Value;

use super::fake::{Fake, disconnected, refused, timeout};
use super::volume::outputs;
use super::{DOC, IN, SKETCH, changed, model, position, sketched, step};
use crate::backend::com::modeling::volume::PHYSICAL_PROPERTIES;
use crate::backend::com::modeling::{Registry, cut_extrude, cut_revolve};
use crate::backend::modeling::{
    CutCheck, CutDone, CutExtent, CutExtrudeSpec, RevolveSpec, Side, VolumeAccuracy,
};
use crate::backend::{BackendError, ErrorKind};

/// The body's volume before and after a scripted cut (cubic metres).
const BEFORE: f64 = 2.5e-6;
const AFTER: f64 = 2.0e-6;

/// The model with a body (one model) whose cutout collections lower its volume to [`AFTER`].
pub(super) fn body() -> Fake {
    let mut f = model();
    f.val("models", "Count", Value::Int(1));
    f.obj("model", "ExtrudedCutouts", "cutouts");
    f.obj("model", "RevolvedCutouts", "cutouts");
    for member in ["AddFinite", "AddThroughAll"] {
        f.obj("cutouts", member, "cutout");
        f.effect(("cutouts", member), ("body", "Volume"), Value::Float(AFTER));
    }
    f
}

fn cut(fake: &Fake, registry: &mut Registry, extent: CutExtent, side: Side) -> CutDone {
    try_cut(fake, registry, extent, side).unwrap()
}

pub(super) fn try_cut(
    fake: &Fake,
    registry: &mut Registry,
    extent: CutExtent,
    side: Side,
) -> Result<CutDone, BackendError> {
    let spec = CutExtrudeSpec::new(DOC, SKETCH, extent, side).unwrap();
    step(fake, registry, |r, g| cut_extrude(r, g, &spec))
}

pub(super) fn turn(fake: &Fake, registry: &mut Registry) -> Result<CutDone, BackendError> {
    let spec = RevolveSpec { document: DOC, sketch: SKETCH, angle: TAU, side: Side::Left };
    step(fake, registry, |r, g| cut_revolve(r, g, &spec))
}

/// Whether a cutout was asked for.
fn added(fake: &Fake) -> bool {
    fake.log().iter().any(|l| l.starts_with("call cutouts."))
}

#[test]
fn a_finite_cut_sends_metres_and_the_plane_side_through_the_first_model() {
    for (side, constant) in [(Side::Right, 2), (Side::Left, 1), (Side::Symmetric, 3)] {
        let fake = body();
        let mut registry = sketched(&fake, false);
        let done = cut(&fake, &mut registry, CutExtent::Finite(IN), side);
        assert_eq!(done.feature.method, "ExtrudedCutouts.AddFinite");
        let log = fake.log();
        let item = position(&log, "call models.Item(1)");
        let collection = position(&log, "get model.ExtrudedCutouts");
        let sent = position(&log, &format!("call cutouts.AddFinite(profile,1,{constant},0.0254)"));
        assert!(item < collection && collection < sent, "{log:?}");
    }
}

#[test]
fn through_all_sends_no_depth() {
    let fake = body();
    let mut registry = sketched(&fake, false);
    let done = cut(&fake, &mut registry, CutExtent::ThroughAll, Side::Left);
    assert_eq!(done.feature.method, "ExtrudedCutouts.AddThroughAll");
    assert!(fake.log().contains(&"call cutouts.AddThroughAll(profile,1,1)".to_owned()));
}

#[test]
fn a_revolved_cut_sends_the_axis_and_radians() {
    let fake = body();
    let mut registry = sketched(&fake, true);
    let done = turn(&fake, &mut registry).unwrap();
    assert_eq!(done.feature.method, "RevolvedCutouts.AddFinite");
    let log = fake.log();
    assert!(log.contains(&"get model.RevolvedCutouts".to_owned()), "{log:?}");
    let sent = format!("call cutouts.AddFinite(profile,axis,1,1,{TAU})");
    assert!(log.contains(&sent), "{log:?}");
    assert_eq!(fake.live_names(), ["axis", "doc", "profile"]);
}

#[test]
fn the_volume_is_read_before_and_after_and_only_the_registry_stays_live() {
    let fake = body();
    let mut registry = sketched(&fake, false);
    let done = cut(&fake, &mut registry, CutExtent::Finite(IN), Side::Right);
    assert_eq!((done.volume_before, done.feature.volume), (Some(BEFORE), Some(AFTER)));
    assert_eq!(done.removed_material(), Some(true));
    assert_eq!(done.feature.shells, Some(1));
    let log = fake.log();
    let read = position(&log, "get body.Volume");
    let sent = position(&log, "call cutouts.AddFinite(profile,1,2,0.0254)");
    assert!(read < sent, "{log:?}");
    assert_eq!(log.iter().filter(|l| *l == "get body.Volume").count(), 2, "{log:?}");
    assert_eq!(fake.live_names(), ["doc", "profile"]);
}

#[test]
fn the_profile_is_hidden_and_the_window_framed_after_a_cut() {
    let fake = body();
    let mut registry = sketched(&fake, false);
    cut(&fake, &mut registry, CutExtent::ThroughAll, Side::Right);
    let log = fake.log();
    let sent = position(&log, "call cutouts.AddThroughAll(profile,1,2)");
    let hidden = position(&log, "put profile.Visible=false");
    let fitted = position(&log, "call view.Fit");
    assert!(sent < hidden && hidden < fitted, "{log:?}");
}

#[test]
fn a_missed_cut_is_reported_with_the_same_volume_and_nothing_is_deleted() {
    let mut fake = body();
    fake.no_effects_on("cutouts");
    let mut registry = sketched(&fake, false);
    let done = cut(&fake, &mut registry, CutExtent::Finite(IN), Side::Left);
    assert_eq!((done.volume_before, done.feature.volume), (Some(BEFORE), Some(BEFORE)));
    assert_eq!(done.removed_material(), Some(false));
    assert!(!fake.log().iter().any(|l| l.contains("Delete")), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc", "profile"]);
}

#[test]
fn a_part_without_a_body_is_refused_before_anything_changes() {
    let mut empty = body();
    empty.val("models", "Count", Value::Int(0));
    let mut registry = sketched(&empty, false);
    let err = try_cut(&empty, &mut registry, CutExtent::ThroughAll, Side::Right).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("se_extrude or se_revolve first"), "{err}");
    assert!(!changed(&empty), "{:?}", empty.log());
    assert_eq!(empty.live_names(), ["doc", "profile"]);

    // A model whose body has no volume is no body either.
    let mut hollow = body();
    hollow.val("body", "Volume", Value::Float(0.0));
    let mut registry = sketched(&hollow, true);
    assert_eq!(turn(&hollow, &mut registry).unwrap_err().kind(), ErrorKind::NotFound);
    assert!(!added(&hollow), "{:?}", hollow.log());
    assert_eq!(hollow.live_names(), ["axis", "doc", "profile"]);
}

#[test]
fn a_revolved_cut_without_an_axis_is_not_found_and_changes_nothing() {
    let fake = body();
    let mut registry = sketched(&fake, false);
    assert_eq!(turn(&fake, &mut registry).unwrap_err().kind(), ErrorKind::NotFound);
    assert!(!changed(&fake), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc", "profile"]);
}

#[test]
fn a_refused_cut_fails_and_releases_every_handle_of_the_call() {
    let mut fake = body();
    fake.fail("cutouts", "AddFinite", refused);
    let mut registry = sketched(&fake, false);
    let err = try_cut(&fake, &mut registry, CutExtent::Finite(IN), Side::Right).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert!(cause.starts_with("ExtrudedCutouts.AddFinite failed"), "{cause}");
    assert_eq!(fake.live_names(), ["doc", "profile"]);
}

#[test]
fn a_timeout_keeps_the_registry_and_a_disconnect_clears_it() {
    let mut fake = body();
    fake.fail("cutouts", "AddThroughAll", timeout);
    let mut registry = sketched(&fake, false);
    let err = try_cut(&fake, &mut registry, CutExtent::ThroughAll, Side::Right).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout);
    assert_eq!(registry.view().sketches.len(), 1);
    assert_eq!(fake.live_names(), ["doc", "profile"]);

    let mut fake = body();
    fake.fail("cutouts", "AddFinite", disconnected);
    let mut registry = sketched(&fake, true);
    assert_eq!(turn(&fake, &mut registry).unwrap_err().kind(), ErrorKind::Disconnected);
    assert!(registry.view().documents.is_empty());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}

/// [`body`] whose volume is computed, before and after a cut, through the method.
fn computed() -> Fake {
    let mut f = body();
    f.val("model", PHYSICAL_PROPERTIES, outputs(Value::Float(BEFORE), 0));
    let after = outputs(Value::Float(AFTER), 0);
    f.effect(("cutouts", "AddFinite"), ("model", PHYSICAL_PROPERTIES), after);
    f
}

#[test]
fn an_accurate_reading_reports_the_volume_removed_and_a_miss_as_before() {
    let fake = computed();
    let mut registry = sketched(&fake, false);
    let done = cut(&fake, &mut registry, CutExtent::Finite(IN), Side::Right);
    assert_eq!(done.accuracy(), VolumeAccuracy::Accurate);
    let CutCheck::Removed(removed) = done.check() else { panic!("{done:?}") };
    assert!((removed - (BEFORE - AFTER)).abs() < 1e-18, "{removed}");

    let mut fake = computed();
    fake.no_effects_on("cutouts");
    let mut registry = sketched(&fake, false);
    let done = cut(&fake, &mut registry, CutExtent::Finite(IN), Side::Right);
    assert_eq!((done.accuracy(), done.check()), (VolumeAccuracy::Accurate, CutCheck::Missed));
}

#[test]
fn an_approximate_reading_alone_does_not_make_an_ok_cut_a_miss() {
    let mut fake = body();
    fake.no_effects_on("cutouts");
    let mut registry = sketched(&fake, false);
    let done = cut(&fake, &mut registry, CutExtent::Finite(IN), Side::Right);
    let read = (done.before_accuracy, done.feature.volume_accuracy, done.check());
    let approximate = VolumeAccuracy::Approximate;
    assert_eq!(read, (approximate, approximate, CutCheck::TooSmallToSee));
}
