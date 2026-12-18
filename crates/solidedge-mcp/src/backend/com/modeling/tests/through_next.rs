// SPDX-License-Identifier: MIT OR Apache-2.0
//! Through-next holes against the scripted double: `Holes.AddThroughNext` with the profile,
//! the side and the hole data and no depth, its `Ex` form with the physical thread last for a
//! thread that is to be modelled, and a refused call. The standard is invented.

use se_com::automation::Value;

use super::DIAMETER;
use super::fake::refused;
use super::hole::{cause, count, one};
use super::tapped::{SIZE, modelled, threaded, unc};
use crate::backend::modeling::hole::{HoleExtent, HoleKind, HoleShape, ThreadDepth};

/// The plain call, as logged.
const PLAIN: &str = "call holes.AddThroughNext(profile,2,data)";
/// The `Ex` call of a thread that is to be modelled, as logged.
const EX: &str = "call holes.AddThroughNextEx(profile,2,data,true)";

/// A simple hole to the next face.
fn simple() -> HoleShape {
    HoleShape { diameter: DIAMETER, kind: HoleKind::Simple, extent: HoleExtent::ThroughNext }
}

/// A tapped hole to the next face with a cosmetic thread.
fn cosmetic() -> HoleShape {
    HoleShape::tapped(unc(ThreadDepth::Full), HoleExtent::ThroughNext)
}

#[test]
fn a_through_next_hole_sends_its_own_call_with_no_depth_and_reads_none() {
    let next = HoleExtent::ThroughNext;
    for (shape, sent, physical) in
        [(simple(), PLAIN, false), (cosmetic(), PLAIN, false), (modelled(next), EX, true)]
    {
        let mut fake = threaded(SIZE);
        fake.val("hole", "CreatePhysicalThread", Value::Bool(true));
        let tapped = matches!(shape.kind, HoleKind::Tapped(_));
        let done = one(&fake, shape).unwrap();
        assert_eq!(count(&fake, sent), 1, "{sent}: {:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 1, "{:?}", fake.log());
        assert_eq!(count(&fake, "get hole.Depth"), 0, "{:?}", fake.log());
        assert_eq!(done.holes[0].depth, None);
        // A tapped hole's thread runs through, as for a through-all hole.
        let through = count(&fake, "put data.ThreadDepthMethod=16");
        assert_eq!(through, usize::from(tapped), "{:?}", fake.log());
        // Only a thread that is to be modelled is read back from the feature.
        let asked = count(&fake, "get hole.CreatePhysicalThread");
        assert_eq!(asked, usize::from(physical), "{:?}", fake.log());
        let read = done.holes[0].thread.as_ref().map(|thread| thread.physical);
        assert_eq!(read, tapped.then_some(physical));
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_refused_through_next_call_deletes_the_unfinished_profile_and_fails() {
    let next = HoleExtent::ThroughNext;
    for (shape, member) in [(simple(), "AddThroughNext"), (modelled(next), "AddThroughNextEx")] {
        let mut fake = threaded(SIZE);
        fake.fail("holes", member, refused);
        let cause = cause(one(&fake, shape));
        assert!(cause.starts_with(&format!("Holes.{member} failed")), "{cause}");
        let deleted = "the unfinished profile of this centre was deleted again";
        assert!(cause.contains(deleted), "{cause}");
        assert_eq!(count(&fake, "call set.Delete"), 1, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}
