// SPDX-License-Identifier: MIT OR Apache-2.0
//! What `se_hole` answers: each hole added, how its centre is held, the thread a tapped hole's
//! data read back, the limits of a fit class, and the body's volumes.

use super::HOLE_VOLUME_TOLERANCE;
use super::thread::ThreadRead;
use super::tolerance::FitRead;
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::{Point, VolumeAccuracy};

/// How one coordinate of a hole's centre is held.
#[derive(Debug, Clone, PartialEq)]
pub enum Located {
    /// By a driving dimension from the base axis.
    Driven {
        /// The dimension's name in the variable table, for `se_variable_set`.
        variable: Option<String>,
        /// What it measures, in metres.
        value: Option<f64>,
    },
    /// The centre lies on the base axis, where a distance dimension of zero cannot be put:
    /// this coordinate is not driven.
    OnAxis,
    /// No driving dimension could be put, with the reason: this coordinate is not driven.
    NotDriven(String),
}

/// One hole `se_hole` added.
#[derive(Debug, Clone, PartialEq)]
pub struct HoleMade {
    /// Its centre on the plane, in metres.
    pub centre: Point,
    /// The feature's name, e.g. `Hole_3`.
    pub name: Option<String>,
    /// The feature's status; a failed hole is deleted again and never listed here.
    pub status: Option<FeatureStatus>,
    /// How the centre's x is held (its distance from the base y axis).
    pub x: Located,
    /// How the centre's y is held (its distance from the base x axis).
    pub y: Located,
    /// The depth read back from a finite hole, in metres.
    pub depth: Option<f64>,
    /// The body's volume after this hole, in cubic metres.
    pub volume_after: Option<f64>,
    /// For a tapped hole: the thread its hole data read back, checked against the size asked.
    pub thread: Option<ThreadRead>,
    /// For a hole with a fit class on its diameter: the limits its hole data read back.
    pub fit: Option<FitRead>,
}

/// What `se_hole` did.
#[derive(Debug, Clone, PartialEq)]
pub struct HoleDone {
    /// The reference plane's name.
    pub plane_name: Option<String>,
    /// The body's volume before the first hole, in cubic metres.
    pub volume_before: Option<f64>,
    /// How the volumes of this call were read: approximate when any was.
    pub volume_accuracy: VolumeAccuracy,
    /// The holes added, in the order of the centres.
    pub holes: Vec<HoleMade>,
    /// The number of shells of the body after the last hole: 1 for one connected solid.
    pub shells: Option<usize>,
}

impl HoleDone {
    /// The body's volume after the last hole.
    #[must_use]
    pub fn volume(&self) -> Option<f64> {
        self.holes.last().and_then(|h| h.volume_after)
    }

    /// The volume all holes removed together, when both volumes were read.
    #[must_use]
    pub fn removed(&self) -> Option<f64> {
        Some(self.volume_before? - self.volume()?)
    }

    /// The body's volume just before hole `index` (0-based) was added: the volume after the
    /// hole before it, or before the call for the first.
    #[must_use]
    pub fn volume_ahead_of(&self, index: usize) -> Option<f64> {
        match index.checked_sub(1) {
            Some(earlier) => self.holes.get(earlier)?.volume_after,
            None => self.volume_before,
        }
    }

    /// The volume hole `index` (0-based) removed.
    #[must_use]
    pub fn removed_by(&self, index: usize) -> Option<f64> {
        Some(self.volume_ahead_of(index)? - self.holes.get(index)?.volume_after?)
    }
}

/// Whether `measured` is smaller than `calculated` by more than [`HOLE_VOLUME_TOLERANCE`] of
/// it: the hole only partly met material.
#[must_use]
pub fn falls_short(measured: f64, calculated: f64) -> bool {
    measured < calculated * (1.0 - HOLE_VOLUME_TOLERANCE)
}
