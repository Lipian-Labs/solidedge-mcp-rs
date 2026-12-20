// SPDX-License-Identifier: MIT OR Apache-2.0
//! A hole between two reference planes (issue 108): [`HoleExtent::FromTo`].
//!
//! Measured on Solid Edge 2026 with a simple hole: `Holes.AddFromTo(profile, from plane, to
//! plane, hole data)` takes no side, and between base plane 1 and a parallel plane 8 mm off it
//! a 6 mm hole removes 226.19 mm^3, a 6 mm cylinder 8 mm long, so the hole runs exactly between
//! the planes and takes no depth. Its `ExtentType` reads 15, as a from/to extrusion's. The other
//! kinds were not measured between planes; the check after the add (status and volume) covers
//! one that fails. A modelled thread is refused between planes (see `Thread::check`): its `Ex`
//! call was not measured.

use super::HoleExtent;
use crate::backend::modeling::Extent;
use crate::backend::modeling::plane::PlaneParent;

impl HoleExtent {
    /// From the plane `from` to the plane `to`, which must be two different planes, as for an
    /// extrusion ([`Extent::from_to`], whose refusal this gives).
    ///
    /// # Errors
    ///
    /// A sentence, for the same plane twice.
    pub fn from_to(from: PlaneParent, to: PlaneParent) -> Result<Self, String> {
        Extent::from_to(from, to)?;
        Ok(Self::FromTo { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::modeling::Units;
    use crate::backend::modeling::hole::thread::THREAD_DEPTH_THROUGH_ALL;
    use crate::backend::modeling::hole::{HoleKind, HoleShape, Thread, ThreadDepth};
    use crate::backend::modeling::plane::PlaneId;

    /// From base plane 1 to the made plane `plane-2`.
    fn between() -> HoleExtent {
        HoleExtent::from_to(PlaneParent::Base(1), PlaneParent::Made(PlaneId(2))).unwrap()
    }

    /// A tapped hole between the planes, its thread modelled when `physical`.
    fn tapped(physical: bool) -> HoleShape {
        let (standard, size) = ("Test Metric".to_owned(), "M6".to_owned());
        let depth = ThreadDepth::Full;
        let thread = Thread { standard, size, depth, left_handed: false, physical };
        HoleShape::tapped(thread, between())
    }

    #[test]
    fn a_hole_between_planes_has_no_depth_and_no_calculated_volume() {
        let shape = HoleShape { diameter: 0.006, kind: HoleKind::Simple, extent: between() };
        assert_eq!(shape.check(Units::Millimetre), Ok(()));
        assert_eq!(shape.volume(), None);
    }

    #[test]
    fn only_a_cosmetic_thread_is_taken_between_planes_and_it_runs_through() {
        assert_eq!(tapped(false).check(Units::Millimetre), Ok(()));
        let HoleKind::Tapped(thread) = tapped(false).kind else { panic!() };
        assert_eq!(thread.depth_method(between()), THREAD_DEPTH_THROUGH_ALL);
        let err = tapped(true).check(Units::Millimetre).unwrap_err();
        let said = "A modelled thread is not offered between two planes yet;";
        assert!(err.starts_with(said), "{err}");
    }

    #[test]
    fn a_hole_runs_between_two_planes_in_either_order() {
        let (base, made) = (PlaneParent::Base(1), PlaneParent::Made(PlaneId(2)));
        for (from, to) in [(base, made), (made, base), (base, PlaneParent::Base(3))] {
            assert_eq!(HoleExtent::from_to(from, to), Ok(HoleExtent::FromTo { from, to }));
        }
    }

    #[test]
    fn the_same_plane_twice_is_refused_as_for_an_extrusion() {
        for plane in [PlaneParent::Base(2), PlaneParent::Made(PlaneId(4))] {
            let err = HoleExtent::from_to(plane, plane).unwrap_err();
            assert_eq!(Err(err), Extent::from_to(plane, plane));
        }
    }
}
