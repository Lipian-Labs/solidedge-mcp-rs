// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of the cutout tools (`se_cut_extrude`, `se_cut_revolve`) and their checks.
//!
//! A cutout that misses the body, or goes away from it, raises no error in Solid Edge: the
//! feature is added with a failed status and the volume stays the same (measured on Solid Edge
//! 2026). So the body's volume is read before and after, and a cut that did not lower it by more
//! than [`CUT_VOLUME_TOLERANCE`] of the volume is reported as a miss.

use super::{DocId, FeatureDone, RevolveSpec, Side, SketchId};

/// The share of the body's volume a cut must remove to count as removing material: far above
/// the rounding of a recomputed volume, far below any real cut.
pub const CUT_VOLUME_TOLERANCE: f64 = 1e-9;

/// Why a symmetric through-all cut is refused.
const THROUGH_ALL_ONE_SIDE: &str = "A through-all cut goes to one side only: give `side` \
    \"left\" or \"right\". For a cut to both sides use a finite symmetric cut: `distance` \
    with `side` \"symmetric\".";

/// How far an extruded cutout goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CutExtent {
    /// A depth, in metres, positive.
    Finite(f64),
    /// Through the whole body.
    ThroughAll,
}

/// An extruded cutout to create: checked by [`CutExtrudeSpec::new`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutExtrudeSpec {
    /// The document.
    pub document: DocId,
    /// The sketch.
    pub sketch: SketchId,
    /// The depth, or through all.
    pub extent: CutExtent,
    /// The side of the profile plane.
    pub side: Side,
}

impl CutExtrudeSpec {
    /// A checked extruded cutout: through all goes to one side only.
    ///
    /// # Errors
    ///
    /// A sentence, for a symmetric through-all cut (measured: it removes nothing and fails).
    pub fn new(
        document: DocId,
        sketch: SketchId,
        extent: CutExtent,
        side: Side,
    ) -> Result<Self, String> {
        if extent == CutExtent::ThroughAll && side == Side::Symmetric {
            return Err(THROUGH_ALL_ONE_SIDE.to_owned());
        }
        Ok(Self { document, sketch, extent, side })
    }
}

/// A revolved cutout to create: the same arguments as a revolved protrusion.
pub type CutRevolveSpec = RevolveSpec;

/// A cutout `se_cut_extrude` or `se_cut_revolve` created, with the volume before it.
#[derive(Debug, Clone, PartialEq)]
pub struct CutDone {
    /// The body's volume before the cut, in cubic metres.
    pub volume_before: Option<f64>,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(before: Option<f64>, after: Option<f64>) -> CutDone {
        let feature = FeatureDone {
            method: "ExtrudedCutouts.AddFinite",
            before: Some(1),
            after: Some(2),
            feature: None,
            volume: after,
            shells: Some(1),
        };
        CutDone { volume_before: before, feature }
    }

    #[test]
    fn through_all_is_one_sided() {
        let spec = |side| CutExtrudeSpec::new(DocId(1), SketchId(2), CutExtent::ThroughAll, side);
        assert!(spec(Side::Left).is_ok());
        assert!(spec(Side::Right).is_ok());
        let err = spec(Side::Symmetric).unwrap_err();
        assert!(err.contains("finite symmetric cut"), "{err}");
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
}
