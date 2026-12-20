// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of the cutout tools (`se_cut_extrude`, `se_cut_revolve`) and their checks.
//!
//! A cutout that misses the body, or goes away from it, raises no error in Solid Edge: the
//! feature is added with a failed status and the volume stays the same (measured on Solid Edge
//! 2026). So the body's volume is read before and after, and a cut that did not lower it by more
//! than [`CUT_VOLUME_TOLERANCE`] of the volume is reported as a miss ([`CutDone::check`]). An
//! approximate volume (issue 63) is too coarse to tell a small cut from none, so with one a cut
//! whose feature status is OK is not reported as a miss on its volume alone. A through-all,
//! through-next or from/to cut that failed is not left in the model: the backend deletes it
//! again and answers an error (see `extent`).

use super::{DocId, Extent, FeatureDone, RevolveSpec, Side, SketchId, VolumeAccuracy};
use crate::backend::features::FeatureStatus;

/// The share of the body's volume a cut must remove to count as removing material: far above
/// the rounding of a recomputed volume, far below any real cut.
pub const CUT_VOLUME_TOLERANCE: f64 = 1e-9;

/// How far an extruded cutout goes: a depth, through all, to the next face, or from one plane
/// to another.
pub type CutExtent = Extent;

/// An extruded cutout to create: checked by [`CutExtrudeSpec::new`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutExtrudeSpec {
    /// The document.
    pub document: DocId,
    /// The sketch.
    pub sketch: SketchId,
    /// The depth, through all, through next, or from and to.
    pub extent: CutExtent,
    /// The side of the profile plane.
    pub side: Side,
}

impl CutExtrudeSpec {
    /// A checked extruded cutout: through all and through next go to one side only; from and
    /// to takes no side, so `side` is not used then.
    ///
    /// # Errors
    ///
    /// A sentence, for a symmetric through-all or through-next cut (measured: it removes
    /// nothing and fails).
    pub fn new(
        document: DocId,
        sketch: SketchId,
        extent: CutExtent,
        side: Side,
    ) -> Result<Self, String> {
        extent.check_side(side, "cut")?;
        Ok(Self { document, sketch, extent, side })
    }
}

/// A revolved cutout to create: the same arguments as a revolved protrusion.
pub type CutRevolveSpec = RevolveSpec;

/// What the volumes say about a cut ([`CutDone::check`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CutCheck {
    /// It removed this volume, in cubic metres.
    Removed(f64),
    /// The volume did not go down, but it was read approximately and the feature's status is
    /// OK: not taken as a miss.
    TooSmallToSee,
    /// The volume did not go down: the cut missed.
    Missed,
    /// A volume could not be read.
    Unknown,
}

/// A cutout `se_cut_extrude` or `se_cut_revolve` created, with the volume before it.
#[derive(Debug, Clone, PartialEq)]
pub struct CutDone {
    /// The body's volume before the cut, in cubic metres.
    pub volume_before: Option<f64>,
    /// How `volume_before` was read.
    pub before_accuracy: VolumeAccuracy,
    /// The feature and the body after the cut.
    pub feature: FeatureDone,
}

impl CutDone {
    /// The volume removed, in cubic metres, when both volumes were read.
    #[must_use]
    pub fn removed(&self) -> Option<f64> {
        Some(self.volume_before? - self.feature.volume?)
    }

    /// Whether the cut removed material (more than [`CUT_VOLUME_TOLERANCE`] of the volume
    /// before it); `None` when a volume was not read.
    #[must_use]
    pub fn removed_material(&self) -> Option<bool> {
        let before = self.volume_before?;
        Some(self.removed()? > before.abs() * CUT_VOLUME_TOLERANCE)
    }

    /// How the volumes were read: approximate when either was.
    #[must_use]
    pub fn accuracy(&self) -> VolumeAccuracy {
        self.before_accuracy.with(self.feature.volume_accuracy)
    }

    /// What the volumes say: a cut that did not remove material ([`CutDone::removed_material`])
    /// is a miss, unless the volumes were read approximately and the feature's status is OK.
    #[must_use]
    pub fn check(&self) -> CutCheck {
        let status = self.feature.feature.as_ref().and_then(|f| f.status);
        let coarse = self.accuracy() == VolumeAccuracy::Approximate;
        match (self.removed(), self.removed_material()) {
            (Some(removed), Some(true)) => CutCheck::Removed(removed),
            (_, Some(false)) if coarse && status == Some(FeatureStatus::Ok) => {
                CutCheck::TooSmallToSee
            }
            (_, Some(false)) => CutCheck::Missed,
            _ => CutCheck::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::features::FeatureInfo;

    fn done(before: Option<f64>, after: Option<f64>) -> CutDone {
        let feature = FeatureDone {
            method: "ExtrudedCutouts.AddFinite",
            before: Some(1),
            after: Some(2),
            feature: None,
            extent_type: None,
            volume: after,
            volume_accuracy: VolumeAccuracy::Accurate,
            shells: Some(1),
        };
        CutDone { volume_before: before, before_accuracy: VolumeAccuracy::Accurate, feature }
    }

    /// A cut that left the volume as it was, read as `(before, after)`, with the feature's
    /// `status`.
    fn unchanged(
        accuracy: (VolumeAccuracy, VolumeAccuracy),
        status: Option<FeatureStatus>,
    ) -> CutDone {
        let mut cut = done(Some(1.0e-4), Some(1.0e-4));
        (cut.before_accuracy, cut.feature.volume_accuracy) = accuracy;
        cut.feature.feature = Some(FeatureInfo { read: true, status, ..FeatureInfo::default() });
        cut
    }

    #[test]
    fn through_all_and_through_next_are_one_sided() {
        for extent in [CutExtent::ThroughAll, CutExtent::ThroughNext] {
            let spec = |side| CutExtrudeSpec::new(DocId(1), SketchId(2), extent, side);
            assert!(spec(Side::Left).is_ok());
            assert!(spec(Side::Right).is_ok());
            let err = spec(Side::Symmetric).unwrap_err();
            assert!(err.contains("finite symmetric cut"), "{err}");
        }
        let finite = CutExtent::Finite(0.01);
        let symmetric = CutExtrudeSpec::new(DocId(1), SketchId(2), finite, Side::Symmetric);
        assert_eq!(symmetric.unwrap().extent, finite);
    }

    #[test]
    fn a_cut_must_lower_the_volume_beyond_the_tolerance() {
        let cut = done(Some(1.0e-4), Some(0.9e-4));
        assert!((cut.removed().unwrap() - 0.1e-4).abs() < 1e-15);
        assert_eq!(cut.removed_material(), Some(true));
        assert_eq!(done(Some(1.0e-4), Some(1.0e-4)).removed_material(), Some(false));
        let noise = 1.0e-4 * CUT_VOLUME_TOLERANCE / 2.0;
        assert_eq!(done(Some(1.0e-4), Some(1.0e-4 - noise)).removed_material(), Some(false));
        assert_eq!(done(Some(1.0e-4), Some(1.1e-4)).removed_material(), Some(false));
        assert_eq!(done(None, Some(1.0e-4)).removed_material(), None);
        assert_eq!(done(Some(1.0e-4), None).removed(), None);
    }

    #[test]
    fn an_accurate_reading_keeps_the_rule_of_the_tolerance() {
        let cut = done(Some(1.0e-4), Some(0.9e-4));
        assert!(matches!(cut.check(), CutCheck::Removed(r) if (r - 0.1e-4).abs() < 1e-15));
        let accurate = (VolumeAccuracy::Accurate, VolumeAccuracy::Accurate);
        let ok = unchanged(accurate, Some(FeatureStatus::Ok));
        assert_eq!((ok.accuracy(), ok.check()), (VolumeAccuracy::Accurate, CutCheck::Missed));
        assert_eq!(done(None, Some(1.0e-4)).check(), CutCheck::Unknown);
    }

    #[test]
    fn an_approximate_reading_alone_does_not_make_an_ok_cut_a_miss() {
        use VolumeAccuracy::{Accurate, Approximate};
        for accuracy in [(Approximate, Accurate), (Accurate, Approximate)] {
            let ok = unchanged(accuracy, Some(FeatureStatus::Ok));
            assert_eq!((ok.accuracy(), ok.check()), (Approximate, CutCheck::TooSmallToSee));
        }
        let approximate = (Approximate, Approximate);
        assert_eq!(unchanged(approximate, Some(FeatureStatus::Failed)).check(), CutCheck::Missed);
        assert_eq!(unchanged(approximate, None).check(), CutCheck::Missed);
        let mut unread = unchanged(approximate, Some(FeatureStatus::Ok));
        unread.volume_before = None;
        assert_eq!(unread.check(), CutCheck::Unknown);
    }
}
