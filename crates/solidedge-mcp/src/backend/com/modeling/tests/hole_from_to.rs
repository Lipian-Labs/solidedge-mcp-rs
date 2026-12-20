// SPDX-License-Identifier: MIT OR Apache-2.0
//! From/to holes against the scripted double (issue 108): `Holes.AddFromTo` with the profile,
//! the two planes in the order asked (a base plane fetched and released again, a made plane
//! from the registry) and the hole data, no side and no depth; a failed hole deleted again with
//! causes that name the planes; and a plane not made in the session refused before anything
//! changes. Names and numbers are invented, except the constants the code under test sends.

use se_com::automation::Value;

use super::fake::Fake;
use super::hole::{AFTER, OFF_AXES, cause, count, drilled, parted, place, spec};
use super::{DIAMETER, DOC, STATUS_OK, step};
use crate::backend::com::modeling::{Registry, plane};
use crate::backend::modeling::Units;
use crate::backend::modeling::hole::{HoleDone, HoleExtent, HoleKind, HoleShape};
use crate::backend::modeling::plane::{PlaneId, PlaneParent, PlaneSite, PlaneSpec};
use crate::backend::{BackendError, ErrorKind};

/// The status of a feature that failed.
const STATUS_FAILED: i64 = 1_216_476_311;
/// The three base planes, and `plane-1`, which [`with_made_plane`] makes.
const ONE: PlaneParent = PlaneParent::Base(1);
const TWO: PlaneParent = PlaneParent::Base(2);
const THREE: PlaneParent = PlaneParent::Base(3);
const MADE: PlaneParent = PlaneParent::Made(PlaneId(1));
/// The handles left live after a call: the document and the made plane, which the registry
/// keeps.
const KEPT: [&str; 2] = ["doc", "made"];

/// A simple hole from `from` to `to`.
fn between((from, to): (PlaneParent, PlaneParent)) -> HoleShape {
    let extent = HoleExtent::from_to(from, to).unwrap();
    HoleShape { diameter: DIAMETER, kind: HoleKind::Simple, extent }
}

/// A part with a body whose `Holes.AddFromTo` answers a good hole that lowers the volume, and
/// whose `RefPlanes` adds the plane `made`.
fn scripted(shape: &HoleShape) -> Fake {
    let mut f = drilled(shape);
    f.obj("holes", "AddFromTo", "hole");
    f.effect(("holes", "AddFromTo"), ("body", "Volume"), Value::Float(AFTER));
    f.obj("planes", "AddParallelByDistance", "made");
    f.val("made", "Name", Value::Str("RefPlane_4".to_owned()));
    f.val("made", "Status", Value::Int(STATUS_OK));
    f.val("made", "Global", Value::Bool(true));
    f
}

/// A registry holding `doc-1` and a plane 5 mm off base plane 1 as `plane-1`; the log starts
/// empty.
fn with_made_plane(fake: &Fake) -> Registry {
    let mut registry = parted(fake);
    let site = PlaneSite::of_base(1).unwrap();
    let spec = PlaneSpec::new(DOC, site, (5.0, Units::Millimetre)).unwrap();
    let done = step(fake, &mut registry, |r, g| plane(r, g, &spec)).unwrap();
    assert_eq!(done.id, Some(PlaneId(1)));
    fake.clear_log();
    registry
}

/// One hole between `planes` at the centre off both axes, in a part with `plane-1`.
fn run(fake: &Fake, planes: (PlaneParent, PlaneParent)) -> Result<HoleDone, BackendError> {
    let mut registry = with_made_plane(fake);
    place(fake, &mut registry, &spec(&[OFF_AXES], between(planes)))
}

#[test]
fn a_from_to_hole_sends_its_two_planes_in_the_order_asked_with_no_side_and_no_depth() {
    for (planes, sent) in [
        ((ONE, THREE), "call holes.AddFromTo(profile,plane1,plane3,data)"),
        ((MADE, ONE), "call holes.AddFromTo(profile,made,plane1,data)"),
        ((TWO, MADE), "call holes.AddFromTo(profile,plane2,made,data)"),
    ] {
        let fake = scripted(&between(planes));
        let done = run(&fake, planes).unwrap();
        assert_eq!((done.holes.len(), done.holes[0].depth), (1, None));
        let log = fake.log();
        assert_eq!(count(&fake, sent), 1, "{sent}: {log:?}");
        assert_eq!(count(&fake, "call holes."), 1, "{log:?}");
        for unread in ["get hole.Depth", "get hole.CreatePhysicalThread", "call hole.Delete"] {
            assert_eq!(count(&fake, unread), 0, "{unread}: {log:?}");
        }
        assert_eq!(fake.live_names(), KEPT, "{sent}");
    }
}

#[test]
fn a_failed_from_to_hole_is_deleted_again_and_its_causes_name_the_planes() {
    let mut fake = scripted(&between((ONE, MADE)));
    fake.val("hole", "Status", Value::Int(STATUS_FAILED));
    let cause = cause(run(&fake, (ONE, MADE)));
    assert!(cause.contains("removed no material"), "{cause}");
    let named = "there is no material between reference plane 1 and plane-1 there";
    assert!(cause.contains(named), "{cause}");
    assert!(!cause.contains("`side`"), "{cause}");
    assert_eq!(count(&fake, "call hole.Delete"), 1, "{:?}", fake.log());
    assert_eq!(fake.live_names(), KEPT);
}

#[test]
fn a_plane_not_made_in_the_session_is_refused_before_anything_changes() {
    let unknown = (ONE, PlaneParent::Made(PlaneId(9)));
    let fake = scripted(&between(unknown));
    let err = run(&fake, unknown).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound, "{err}");
    assert!(err.to_string().contains("plane plane-9"), "{err}");
    for change in ["call datas.Add", "call sets.Add", "call holes."] {
        assert_eq!(count(&fake, change), 0, "{change}: {:?}", fake.log());
    }
    assert_eq!(fake.live_names(), KEPT);
}
