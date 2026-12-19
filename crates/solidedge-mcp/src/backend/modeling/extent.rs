// SPDX-License-Identifier: MIT OR Apache-2.0
//! How far an extruded protrusion or cutout goes: a distance, through all, or to the next face
//! (issue 108).
//!
//! Measured on Solid Edge 2026. A through-next extrusion ends on the first face of the body
//! ahead of the profile; a through-all one goes through the whole body. Both go to one side of
//! the profile plane only: with a symmetric side the feature is made with a failed status, so
//! that is refused here. With nothing ahead of the profile on that side Solid Edge raises no
//! error either: the feature is made, its status reads failed and the volume stays, so the
//! backend deletes it again and answers an error. The made feature's `ExtentType` reads
//! [`EXTENT_FINITE`], [`EXTENT_THROUGH_NEXT`] or [`EXTENT_THROUGH_ALL`].

use super::{DocId, Side, SketchId};

/// `ExtentType` of a feature with a distance.
pub const EXTENT_FINITE: i64 = 13;
/// `ExtentType` of a feature that ends on the next face.
pub const EXTENT_THROUGH_NEXT: i64 = 14;
/// `ExtentType` of a feature between two faces or planes (not offered).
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
}

impl Extent {
    /// `through all` or `through next`; nothing for a distance.
    #[must_use]
    pub fn words(self) -> Option<&'static str> {
        match self {
            Self::Finite(_) => None,
            Self::ThroughAll => Some("through all"),
            Self::ThroughNext => Some("through next"),
        }
    }

    /// The `ExtentType` number a feature made with this extent reads.
    #[must_use]
    pub fn extent_type(self) -> i64 {
        match self {
            Self::Finite(_) => EXTENT_FINITE,
            Self::ThroughAll => EXTENT_THROUGH_ALL,
            Self::ThroughNext => EXTENT_THROUGH_NEXT,
        }
    }

    /// Whether this extent may go to `side`: only a distance goes to both sides. `what` is the
    /// feature in words, `cut` or `extrusion`.
    ///
    /// # Errors
    ///
    /// A sentence, for a symmetric through-all or through-next feature (measured: it fails).
    pub fn check_side(self, side: Side, what: &str) -> Result<(), String> {
        let (Some(words), Side::Symmetric) = (self.words(), side) else {
            return Ok(());
        };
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
    /// The distance, through all, or through next. Only a distance makes the first feature of
    /// a part; the backend refuses the others there.
    pub extent: Extent,
    /// The side of the profile plane.
    pub side: Side,
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn each_extent_has_its_words_and_its_extent_type() {
        for (extent, words, raw) in [
            (Extent::Finite(0.01), None, EXTENT_FINITE),
            (Extent::ThroughNext, Some("through next"), EXTENT_THROUGH_NEXT),
            (Extent::ThroughAll, Some("through all"), EXTENT_THROUGH_ALL),
        ] {
            assert_eq!((extent.words(), extent.extent_type()), (words, raw));
            assert_eq!(extent_type_words(raw), words.unwrap_or("finite"));
        }
        assert_eq!(extent_type_words(EXTENT_FROM_TO), "from and to");
        assert_eq!(extent_type_words(0), "another extent");
    }
}
