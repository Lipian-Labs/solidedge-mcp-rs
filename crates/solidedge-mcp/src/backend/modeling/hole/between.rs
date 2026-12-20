// SPDX-License-Identifier: MIT OR Apache-2.0
//! A hole between two reference planes (issue 108): [`HoleExtent::FromTo`].
//!
//! Measured on Solid Edge 2026, the profile always on base plane 1 and the planes parallel to
//! it: `Holes.AddFromTo(profile, from plane, to plane, hole data)` takes no side. A simple hole
//! runs exactly between the planes in either order and takes no depth: from a plane 12 mm off
//! plane 1 to one 20 mm off it a 6 mm hole removes 226.19 mm^3, a 6 mm cylinder 8 mm long, also
//! as a closed void in a block lifted off plane 1. A tapped hole (M6, cosmetic thread) runs
//! between them the same way: 151.91 mm^3 both ways, a cylinder 8 mm long of the tap drill
//! diameter. Its `ExtentType` reads 15, as a from/to extrusion's.
//!
//! A hole with a head does not: Solid Edge ignores `from`, puts the head on the profile plane
//! and ends the hole on `to`. A 5 mm hole with a counterbore 9 mm wide and 3 mm deep, in a block
//! from plane 1 to 20 mm, removes 367.57 mm^3 to the 12 mm plane, from the 20 mm plane as from a
//! 5 mm one (the counterbore on plane 1 and the hole down to 12 mm), and 524.65 mm^3 from the
//! 12 mm plane to the 20 mm one; a 9 mm countersink at 90 degrees from 20 mm to 12 mm removes
//! 275.41 mm^3, the countersunk hole from plane 1 to 12 mm. With the profile plane itself as
//! `from` the counterbore hole is made as asked; with it as `to` the hole fails. So a hole with
//! a head between planes must start on its `plane` (`HoleShape::check_head_start`); the same
//! plane as `to` is then the same plane twice, refused by [`HoleExtent::from_to`]. The check
//! after the add (status and volume) covers a hole that fails all the same.

use super::{HoleExtent, HoleKind, HoleShape};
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

impl HoleKind {
    /// Whether the hole has a head on its plane: a counterbore, a countersink or a
    /// counterdrill (not measured between planes; its head is a counterbore's and a cone).
    #[must_use]
    pub fn has_head(&self) -> bool {
        matches!(
            self,
            Self::Counterbore { .. } | Self::Countersink { .. } | Self::Counterdrill { .. }
        )
    }
}

impl HoleShape {
    /// A hole with a head between two planes must start on `plane`, the base reference plane
    /// its centres lie on: Solid Edge puts the head there whatever `from` is (see the module
    /// docs). Any other hole, and any other extent, passes.
    ///
    /// # Errors
    ///
    /// A sentence that names the kind, the plane given as `from_plane` and `plane`.
    pub(super) fn check_head_start(&self, plane: u8) -> Result<(), String> {
        let HoleExtent::FromTo { from, .. } = self.extent else {
            return Ok(());
        };
        if !self.kind.has_head() || from == PlaneParent::Base(plane) {
            return Ok(());
        }
        Err(format!(
            "A {} hole between two planes starts on `plane`, where its head sits, whatever \
             `from_plane` says ({from} here); give `from_plane` the same plane as `plane` \
             (reference plane {plane} here), or use a simple hole.",
            self.kind.label()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::modeling::Units;
    use crate::backend::modeling::hole::thread::THREAD_DEPTH_THROUGH_ALL;
    use crate::backend::modeling::hole::{Thread, ThreadDepth};
    use crate::backend::modeling::plane::PlaneId;

    /// From base plane 1 to the made plane `plane-2`.
    fn between() -> HoleExtent {
        HoleExtent::from_to(PlaneParent::Base(1), PlaneParent::Made(PlaneId(2))).unwrap()
    }

    /// From the made plane `plane-2` to base plane 1.
    fn reversed() -> HoleExtent {
        HoleExtent::from_to(PlaneParent::Made(PlaneId(2)), PlaneParent::Base(1)).unwrap()
    }

    /// A tapped hole between the planes, its thread modelled when `physical`.
    fn tapped(physical: bool) -> HoleShape {
        let (standard, size) = ("Test Metric".to_owned(), "M6".to_owned());
        let depth = ThreadDepth::Full;
        let thread = Thread { standard, size, depth, left_handed: false, physical };
        HoleShape::tapped(thread, between())
    }

    /// The three kinds with a head, with sizes that fit a 5 mm hole.
    fn headed() -> [HoleKind; 3] {
        [
            HoleKind::Counterbore { diameter: 0.009, depth: 0.003 },
            HoleKind::Countersink { diameter: 0.009, angle_deg: 90.0 },
            HoleKind::Counterdrill { diameter: 0.009, depth: 0.003, angle_deg: 118.0 },
        ]
    }

    #[test]
    fn a_hole_between_planes_has_no_depth_and_no_calculated_volume() {
        let shape = HoleShape { diameter: 0.006, kind: HoleKind::Simple, extent: between() };
        assert_eq!(shape.check(Units::Millimetre), Ok(()));
        assert_eq!(shape.volume(), None);
    }

    #[test]
    fn a_cosmetic_and_a_modelled_thread_are_taken_between_planes_and_run_through() {
        for physical in [false, true] {
            assert_eq!(tapped(physical).check(Units::Millimetre), Ok(()), "{physical}");
            let HoleKind::Tapped(thread) = tapped(physical).kind else { panic!() };
            assert_eq!(thread.depth_method(between()), THREAD_DEPTH_THROUGH_ALL);
        }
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

    #[test]
    fn only_the_counterbore_countersink_and_counterdrill_have_a_head() {
        assert!(headed().iter().all(HoleKind::has_head));
        assert!(!HoleKind::Simple.has_head());
        let HoleKind::Tapped(thread) = tapped(false).kind else { panic!() };
        assert!(!HoleKind::Tapped(thread).has_head());
    }

    #[test]
    fn a_hole_with_a_head_between_planes_that_starts_on_its_plane_is_taken() {
        for kind in headed() {
            let shape = HoleShape { diameter: 0.005, kind, extent: between() };
            assert_eq!(shape.check_head_start(1), Ok(()), "{shape:?}");
        }
    }

    #[test]
    fn a_hole_with_a_head_between_planes_that_starts_elsewhere_is_refused() {
        let labels = ["counterbore", "countersink", "counterdrill"];
        for (kind, label) in headed().into_iter().zip(labels) {
            let shape = HoleShape { diameter: 0.005, kind, extent: reversed() };
            let err = shape.check_head_start(1).unwrap_err();
            let said = format!(
                "A {label} hole between two planes starts on `plane`, where its head sits, \
                 whatever `from_plane` says (plane-2 here); give `from_plane` the same plane as \
                 `plane` (reference plane 1 here), or use a simple hole."
            );
            assert_eq!(err, said);
        }
    }

    #[test]
    fn a_head_on_another_base_plane_than_from_is_refused_too() {
        let kind = HoleKind::Counterbore { diameter: 0.009, depth: 0.003 };
        let shape = HoleShape { diameter: 0.005, kind, extent: between() };
        let err = shape.check_head_start(3).unwrap_err();
        assert!(err.contains("(reference plane 1 here)"), "{err}");
        assert!(err.contains("(reference plane 3 here)"), "{err}");
    }

    #[test]
    fn a_hole_without_a_head_may_start_on_any_plane() {
        let simple = HoleShape { diameter: 0.006, kind: HoleKind::Simple, extent: reversed() };
        assert_eq!(simple.check_head_start(1), Ok(()));
        let HoleKind::Tapped(thread) = tapped(true).kind else { panic!() };
        assert_eq!(HoleShape::tapped(thread, reversed()).check_head_start(1), Ok(()));
    }

    #[test]
    fn a_hole_with_a_head_and_another_extent_is_not_asked_about_planes() {
        let kind = HoleKind::Counterbore { diameter: 0.009, depth: 0.003 };
        let shape = HoleShape { diameter: 0.005, kind, extent: HoleExtent::ThroughAll };
        assert_eq!(shape.check_head_start(2), Ok(()));
    }
}
