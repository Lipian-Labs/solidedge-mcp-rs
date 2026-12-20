// SPDX-License-Identifier: MIT OR Apache-2.0
//! How far an extruded protrusion or cutout goes: a distance, through all, to the next face,
//! or from one plane to another (issue 108).
//!
//! Measured on Solid Edge 2026. A through-next extrusion ends on the first face of the body
//! ahead of the profile; a through-all one goes through the whole body. Both go to one side of
//! the profile plane only: with a symmetric side the feature is made with a failed status, so
//! that is refused here. With nothing ahead of the profile on that side Solid Edge raises no
//! error either: the feature is made, its status reads failed and the volume stays, so the
//! backend deletes it again and answers an error. The made feature's `ExtentType` reads
//! [`EXTENT_FINITE`], [`EXTENT_THROUGH_NEXT`], [`EXTENT_FROM_TO`] or [`EXTENT_THROUGH_ALL`].
//!
//! A from/to extrusion runs between two reference planes, in either order, whether or not the
//! profile's own plane is one of them. It takes no side of the profile plane. Two planes that
//! do not touch the part make a protrusion a separate lump, with no error. The same plane twice
//! makes a feature with a failed status, so that is refused here; a cut between planes outside
//! the part fails the same way and is deleted again, as above.

use super::plane::PlaneParent;
use super::{DocId, Side, SketchId};

/// `ExtentType` of a feature with a distance.
pub const EXTENT_FINITE: i64 = 13;
/// `ExtentType` of a feature that ends on the next face.
pub const EXTENT_THROUGH_NEXT: i64 = 14;
/// `ExtentType` of a feature between two faces or planes ([`Extent::FromTo`]).
pub const EXTENT_FROM_TO: i64 = 15;
/// `ExtentType` of a feature through the whole body.
pub const EXTENT_THROUGH_ALL: i64 = 16;

/// How far an extrusion goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Extent {
    /// A distance or depth, in metres, positive.
    Finite(f64),
    /// Through the whole body.
    ThroughAll,
    /// To the next face of the body ahead of the profile.
    ThroughNext,
    /// From one reference plane to another; the side of the profile plane does not apply.
    FromTo {
        /// The plane it starts from.
        from: PlaneParent,
        /// The plane it ends at.
        to: PlaneParent,
    },
}

impl Extent {
    /// From the plane `from` to the plane `to`, which must be two different planes.
    ///
    /// # Errors
    ///
    /// A sentence, for the same plane twice (measured: the feature fails).
    pub fn from_to(from: PlaneParent, to: PlaneParent) -> Result<Self, String> {
        if from == to {
            return Err(format!(
                "`from_plane` and `to_plane` both name {from}; give two different planes: the \
                 feature runs from one to the other."
            ));
        }
        Ok(Self::FromTo { from, to })
    }

    /// `through all`, `through next` or `from and to`; nothing for a distance.
    #[must_use]
    pub fn words(self) -> Option<&'static str> {
        match self {
            Self::Finite(_) => None,
            Self::ThroughAll => Some("through all"),
            Self::ThroughNext => Some("through next"),
            Self::FromTo { .. } => Some("from and to"),
        }
    }

    /// The `ExtentType` number a feature made with this extent reads.
    #[must_use]
    pub fn extent_type(self) -> i64 {
        match self {
            Self::Finite(_) => EXTENT_FINITE,
            Self::ThroughAll => EXTENT_THROUGH_ALL,
            Self::ThroughNext => EXTENT_THROUGH_NEXT,
            Self::FromTo { .. } => EXTENT_FROM_TO,
        }
    }

    /// Whether this extent may go to `side`: a distance goes to both sides, through all and
    /// through next to one only, and from/to takes no side, so any passes. `what` is the
    /// feature in words, `cut` or `extrusion`.
    ///
    /// # Errors
    ///
    /// A sentence, for a symmetric through-all or through-next feature (measured: it fails).
    pub fn check_side(self, side: Side, what: &str) -> Result<(), String> {
        let (Self::ThroughAll | Self::ThroughNext, Side::Symmetric) = (self, side) else {
            return Ok(());
        };
        let words = self.words().unwrap_or_default();
        Err(format!(
            "A {} {what} goes to one side only: give `side` \"left\" or \"right\". To go to both \
             sides use a finite symmetric {what}: `distance` with `side` \"symmetric\".",
            words.replace(' ', "-")
        ))
    }
}

impl From<f64> for Extent {
    /// A distance in metres as a finite extent.
    fn from(metres: f64) -> Self {
        Self::Finite(metres)
    }
}

/// The words for an `ExtentType` number read back from a feature.
#[must_use]
pub fn extent_type_words(raw: i64) -> &'static str {
    match raw {
        EXTENT_FINITE => "finite",
        EXTENT_THROUGH_NEXT => "through next",
        EXTENT_FROM_TO => "from and to",
        EXTENT_THROUGH_ALL => "through all",
        _ => "another extent",
    }
}

/// An extruded protrusion to create.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtrudeSpec {
    /// The document.
    pub document: DocId,
    /// The sketch.
    pub sketch: SketchId,
    /// The distance, through all, through next, or from and to. Only a distance makes the
    /// first feature of a part; the backend refuses the others there.
    pub extent: Extent,
    /// The side of the profile plane; not used from and to.
    pub side: Side,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::modeling::plane::PlaneId;

    #[test]
    fn only_a_distance_goes_to_both_sides() {
        for side in [Side::Left, Side::Right, Side::Symmetric] {
            assert!(Extent::Finite(0.01).check_side(side, "cut").is_ok(), "{side:?}");
        }
        for (extent, named) in
            [(Extent::ThroughAll, "A through-all cut"), (Extent::ThroughNext, "A through-next cut")]
        {
            assert!(extent.check_side(Side::Left, "cut").is_ok());
            assert!(extent.check_side(Side::Right, "cut").is_ok());
            let err = extent.check_side(Side::Symmetric, "cut").unwrap_err();
            assert!(err.starts_with(named), "{err}");
            assert!(err.contains("finite symmetric cut"), "{err}");
        }
    }

    /// From base plane 1 to the made plane `plane-2`.
    fn between() -> Extent {
        Extent::from_to(PlaneParent::Base(1), PlaneParent::Made(PlaneId(2))).unwrap()
    }

    #[test]
    fn a_from_to_extent_takes_any_side_because_it_has_none() {
        for side in [Side::Left, Side::Right, Side::Symmetric] {
            assert!(between().check_side(side, "extrusion").is_ok(), "{side:?}");
        }
    }

    #[test]
    fn a_from_to_extent_takes_two_planes_in_either_order() {
        let (base, made) = (PlaneParent::Base(1), PlaneParent::Made(PlaneId(2)));
        for (from, to) in [(base, made), (made, base), (base, PlaneParent::Base(3))] {
            assert_eq!(Extent::from_to(from, to), Ok(Extent::FromTo { from, to }));
        }
    }

    #[test]
    fn a_from_to_extent_refuses_the_same_plane_twice() {
        for (plane, named) in [
            (PlaneParent::Base(2), "both name reference plane 2;"),
            (PlaneParent::Made(PlaneId(4)), "both name plane-4;"),
        ] {
            let err = Extent::from_to(plane, plane).unwrap_err();
            assert!(err.starts_with("`from_plane` and `to_plane`"), "{err}");
            assert!(err.contains(named), "{err}");
            assert!(err.contains("give two different planes"), "{err}");
        }
    }

    #[test]
    fn each_extent_has_its_words_and_its_extent_type() {
        for (extent, words, raw) in [
            (Extent::Finite(0.01), None, EXTENT_FINITE),
            (Extent::ThroughNext, Some("through next"), EXTENT_THROUGH_NEXT),
            (Extent::ThroughAll, Some("through all"), EXTENT_THROUGH_ALL),
            (between(), Some("from and to"), EXTENT_FROM_TO),
        ] {
            assert_eq!((extent.words(), extent.extent_type()), (words, raw));
            assert_eq!(extent_type_words(raw), words.unwrap_or("finite"));
        }
        assert_eq!(extent_type_words(0), "another extent");
    }
}
