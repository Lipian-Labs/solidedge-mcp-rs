// SPDX-License-Identifier: MIT OR Apache-2.0
//! From/to extrusions against the scripted double (issue 108): the add call with its two
//! planes in the order asked (a base plane fetched and released again, a made plane from the
//! registry), no side of the profile plane, the extent type read back, a feature that failed
//! deleted again with a reason that names the planes, a plane not made in the session, and the
//! first feature of a part. Names and numbers are invented, except the constants the code under
//! test sends or compares.

use se_com::automation::Value;

use super::cutout::body;
use super::fake::Fake;
use super::{DOC, SKETCH, STATUS_OK, changed, model, position, sketched, step};
use crate::backend::com::modeling::{Registry, cut_extrude, extrude, plane};
use crate::backend::modeling::plane::{PlaneId, PlaneParent, PlaneSite, PlaneSpec};
use crate::backend::modeling::{
    CutExtrudeSpec, EXTENT_FROM_TO, Extent, ExtrudeSpec, FeatureDone, Side, Units,
};
use crate::backend::{BackendError, ErrorKind};

/// The status of a feature that failed.
const STATUS_FAILED: i64 = 1_216_476_311;
/// The body's volume after a scripted protrusion and after a scripted cut (cubic metres).
const AFTER_PROTRUSION: f64 = 2.75e-6;
const AFTER_CUT: f64 = 2.0e-6;
/// The handles left live after a call: the document, the sketch's profile and the made plane,
/// which the registry keeps.
const KEPT: [&str; 3] = ["doc", "made", "profile"];

/// One from/to extrusion: what is asked, and the add call as logged, written by hand.
struct Case {
    /// A cutout, else a protrusion.
    cut: bool,
    /// The plane it starts from.
    from: PlaneParent,
    /// The plane it ends at.
    to: PlaneParent,
    /// The add call as logged.
    sent: &'static str,
}

impl Case {
    /// The scripted feature, which is also the feature in words, and the method the answer
    /// names.
    fn names(&self) -> (&'static str, &'static str) {
        if self.cut {
            ("cutout", "ExtrudedCutouts.AddFromTo")
        } else {
            ("protrusion", "ExtrudedProtrusions.AddFromTo")
        }
    }
}

/// `plane-1`, which [`registered`] makes.
const MADE: PlaneParent = PlaneParent::Made(PlaneId(1));

/// A protrusion and a cutout, each with a base plane and the made plane in either order, and
/// a cutout between two base planes.
fn cases() -> [Case; 4] {
    [
        Case {
            cut: false,
            from: PlaneParent::Base(1),
            to: MADE,
            sent: "call protrusions.AddFromTo(profile,1,plane1,made)",
        },
        Case {
            cut: false,
            from: MADE,
            to: PlaneParent::Base(3),
            sent: "call protrusions.AddFromTo(profile,1,made,plane3)",
        },
        Case {
            cut: true,
            from: PlaneParent::Base(3),
            to: PlaneParent::Base(1),
            sent: "call cutouts.AddFromTo(profile,1,plane3,plane1)",
        },
        Case {
            cut: true,
            from: MADE,
            to: PlaneParent::Base(1),
            sent: "call cutouts.AddFromTo(profile,1,made,plane1)",
        },
    ]
}

/// A part with a body whose `AddFromTo` answers a good feature and changes the volume, and
/// whose `RefPlanes` adds the plane `made`.
fn scripted(cut: bool) -> Fake {
    let mut f = if cut { body() } else { model() };
    f.val("models", "Count", Value::Int(1));
    f.obj("planes", "AddParallelByDistance", "made");
    f.val("made", "Name", Value::Str("RefPlane_4".to_owned()));
    f.val("made", "Status", Value::Int(STATUS_OK));
    f.val("made", "Global", Value::Bool(true));
    let (collection, object, after) = if cut {
        ("cutouts", "cutout", AFTER_CUT)
    } else {
        ("protrusions", "protrusion", AFTER_PROTRUSION)
    };
    f.obj(collection, "AddFromTo", object);
    f.effect((collection, "AddFromTo"), ("body", "Volume"), Value::Float(after));
    f.val(object, "Status", Value::Int(STATUS_OK));
    f.val(object, "ExtentType", Value::Int(EXTENT_FROM_TO));
    f.val(object, "Delete", Value::Empty);
    f
}

/// A registry holding `doc-1`, the ring as `sketch-1` and a plane 5 mm off base plane 1 as
/// `plane-1`; the log starts empty.
fn registered(fake: &Fake) -> Registry {
    let mut registry = sketched(fake, false);
    let site = PlaneSite::of_base(1).unwrap();
    let spec = PlaneSpec::new(DOC, site, (5.0, Units::Millimetre)).unwrap();
    let done = step(fake, &mut registry, |r, g| plane(r, g, &spec)).unwrap();
    assert_eq!(done.id, Some(PlaneId(1)));
    fake.clear_log();
    registry
}

/// Run `case` as the backend does.
fn run(case: &Case, fake: &Fake, registry: &mut Registry) -> Result<FeatureDone, BackendError> {
    let extent = Extent::FromTo { from: case.from, to: case.to };
    if case.cut {
        let spec = CutExtrudeSpec::new(DOC, SKETCH, extent, Side::Right).unwrap();
        return step(fake, registry, |r, g| cut_extrude(r, g, &spec)).map(|done| done.feature);
    }
    let spec = ExtrudeSpec { document: DOC, sketch: SKETCH, extent, side: Side::Right };
    step(fake, registry, |r, g| extrude(r, g, &spec))
}

#[test]
fn each_from_to_add_sends_its_two_planes_in_the_order_asked_and_reads_the_feature_back() {
    for case in cases() {
        let fake = scripted(case.cut);
        let mut registry = registered(&fake);
        let done = run(&case, &fake, &mut registry).unwrap();
        let (object, method) = case.names();
        assert_eq!((done.method, done.extent_type), (method, Some(EXTENT_FROM_TO)));
        let log = fake.log();
        let sent = position(&log, case.sent);
        let status = position(&log, &format!("get {object}.Status"));
        let extent = position(&log, &format!("get {object}.ExtentType"));
        assert!(sent < status && status < extent, "{log:?}");
        for unread in ["Delete", "ExtentSide", "Depth"] {
            assert!(!log.iter().any(|l| l.contains(unread)), "{unread}: {log:?}");
        }
        assert_eq!(fake.live_names(), KEPT, "{}", case.sent);
    }
}

#[test]
fn a_base_plane_is_fetched_from_the_document_before_the_add() {
    let [first, ..] = cases();
    let fake = scripted(first.cut);
    let mut registry = registered(&fake);
    run(&first, &fake, &mut registry).unwrap();
    let log = fake.log();
    let item = position(&log, "call planes.Item(1)");
    assert!(position(&log, "get planes.Count") < item, "{log:?}");
    assert!(item < position(&log, first.sent), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.starts_with("call planes.Item")).count(), 1, "{log:?}");
}

#[test]
fn a_from_to_feature_that_failed_is_deleted_again_and_its_error_names_the_planes() {
    for case in cases() {
        let mut fake = scripted(case.cut);
        let (object, _) = case.names();
        fake.val(object, "Status", Value::Int(STATUS_FAILED));
        let mut registry = registered(&fake);
        let err = run(&case, &fake, &mut registry).unwrap_err();
        let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
        let said = format!(
            "Solid Edge made the from and to {object} with no error, but it failed (its status \
             reads failed): it cannot be made between those two planes (a cut needs the body \
             between them where the profile reaches), so it was deleted again. The sketch was \
             not changed"
        );
        assert_eq!(cause, &said);
        assert!(!cause.contains("`side`"), "{cause}");
        let deleted = format!("call {object}.Delete");
        assert_eq!(fake.log().last(), Some(&deleted), "{:?}", fake.log());
        assert_eq!(registry.view().sketches.len(), 1, "the sketch stays registered");
        assert_eq!(fake.live_names(), KEPT, "{}", case.sent);
    }
}

#[test]
fn a_plane_not_made_in_the_session_is_refused_with_nothing_added() {
    for cut in [false, true] {
        let to = PlaneParent::Made(PlaneId(9));
        let case = Case { cut, from: PlaneParent::Base(1), to, sent: "" };
        let fake = scripted(cut);
        let mut registry = registered(&fake);
        let err = run(&case, &fake, &mut registry).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound, "{err}");
        assert!(err.to_string().contains("plane plane-9"), "{err}");
        assert!(!fake.log().iter().any(|l| l.contains("AddFromTo")), "{:?}", fake.log());
        assert_eq!(fake.live_names(), KEPT);
    }
}

#[test]
fn the_first_feature_of_a_part_needs_a_distance_and_no_plane_is_fetched() {
    let [first, ..] = cases();
    let mut fake = scripted(first.cut);
    fake.val("models", "Count", Value::Int(0));
    let mut registry = registered(&fake);
    let err = run(&first, &fake, &mut registry).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    let text = err.to_string();
    assert!(text.contains("a body in doc-1 for a from and to extrusion"), "{text}");
    assert!(text.contains("the first feature of a part needs a `distance`"), "{text}");
    assert!(!changed(&fake), "{:?}", fake.log());
    assert_eq!(fake.live_names(), KEPT);
}
