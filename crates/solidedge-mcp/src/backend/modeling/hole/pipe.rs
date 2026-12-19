// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pipe threads: the family a thread size belongs to and the table data a pipe size reads back.
//!
//! Measured on Solid Edge 2026 with the hole database "ANSI Inch". A hole database has three
//! thread families: standard, straight pipe (e.g. `1/8-27 NPSM`) and tapered pipe (e.g.
//! `1/8-27 NPT`). The family comes from the size: once the size is put, `ThreadSetting` reads
//! 164, 165 or 166, whatever `SubType` says. A pipe size gets its family's label after the size, and
//! then the size once more, because the label put alone undoes part of the size.
//!
//! A cosmetic pipe hole is a cylinder at the diameter it is cut at, as a standard one, also for
//! a tapered pipe size (`1/8-27 NPT` through 20 mm removed 1288.695 mm^3, a cylinder of its
//! minor diameter 9.05764 mm). Two things differ for a tapered pipe size:
//!
//! - Solid Edge does not model its thread: the hole feature reports the thread as modelled, but
//!   the solid is the same as with a cosmetic thread. So a modelled thread is refused
//!   ([`ThreadRead::is_tapered_pipe`]).
//! - With a thread shorter than the hole, the hole is cut wider than the cylinder (12 mm deep
//!   with a thread 6 mm deep removed 796.011 mm^3 against 773.217). The shape is not
//!   understood, so no volume is calculated then ([`Thread::stops_short`]).
//!
//! The detail members of a pipe size ([`PipeRead`]) are table data: putting them changes
//! nothing in the solid, so they are only read. `ThreadTaperAngle` is in radians, and reads
//! the same (2.5 degrees) for every thread, so it says something for a tapered pipe size only.

use super::HoleExtent;
use super::thread::{Thread, ThreadDepth, ThreadRead};
use crate::backend::modeling::TOLERANCE_M;

/// `HoleData.ThreadSetting` of a standard thread (`igRegularThread`).
pub const THREAD_SETTING_STANDARD: i64 = 164;
/// `HoleData.ThreadSetting` of a straight pipe thread (`igStraightPipeThread`).
pub const THREAD_SETTING_STRAIGHT_PIPE: i64 = 165;
/// `HoleData.ThreadSetting` of a tapered pipe thread (`igTaperedPipeThread`).
pub const THREAD_SETTING_TAPERED_PIPE: i64 = 166;
/// `HoleData.SubType` of a hole whose size is a straight pipe thread.
pub const SUBTYPE_STRAIGHT_PIPE_THREAD: &str = "Straight Pipe Thread";
/// `HoleData.SubType` of a hole whose size is a tapered pipe thread.
pub const SUBTYPE_TAPERED_PIPE_THREAD: &str = "Tapered Pipe Thread";
/// `HoleData.ThreadLocation` of an internal thread (`igInside`).
pub const THREAD_LOCATION_INSIDE: i64 = 4;

/// The family of a thread size in the hole database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadFamily {
    /// A standard thread, e.g. `1/4-20 UNC`.
    Standard,
    /// A straight pipe thread, e.g. `1/8-27 NPSM`.
    StraightPipe,
    /// A tapered pipe thread, e.g. `1/8-27 NPT`.
    TaperedPipe,
}

impl ThreadFamily {
    /// The family `HoleData.ThreadSetting` names; `None` for a number that is none of the
    /// three.
    #[must_use]
    pub fn from_setting(setting: i64) -> Option<Self> {
        match setting {
            THREAD_SETTING_STANDARD => Some(Self::Standard),
            THREAD_SETTING_STRAIGHT_PIPE => Some(Self::StraightPipe),
            THREAD_SETTING_TAPERED_PIPE => Some(Self::TaperedPipe),
            _ => None,
        }
    }

    /// The `HoleData.ThreadSetting` number of this family.
    #[must_use]
    pub fn setting(self) -> i64 {
        match self {
            Self::Standard => THREAD_SETTING_STANDARD,
            Self::StraightPipe => THREAD_SETTING_STRAIGHT_PIPE,
            Self::TaperedPipe => THREAD_SETTING_TAPERED_PIPE,
        }
    }

    /// The `HoleData.SubType` label a pipe family's hole gets after its size; `None` for the
    /// standard family, whose label is put before the size.
    #[must_use]
    pub fn pipe_label(self) -> Option<&'static str> {
        match self {
            Self::Standard => None,
            Self::StraightPipe => Some(SUBTYPE_STRAIGHT_PIPE_THREAD),
            Self::TaperedPipe => Some(SUBTYPE_TAPERED_PIPE_THREAD),
        }
    }

    /// Whether this is one of the two pipe families.
    #[must_use]
    pub fn is_pipe(self) -> bool {
        self.pipe_label().is_some()
    }

    /// The family in words, e.g. `a tapered pipe thread`.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Standard => "a standard thread",
            Self::StraightPipe => "a straight pipe thread",
            Self::TaperedPipe => "a tapered pipe thread",
        }
    }
}

/// The table data a pipe size's hole data reads back; lengths in metres. A member that was
/// not answered is `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PipeRead {
    /// `InternalThreadDescription`; empty for a straight pipe size.
    pub description: Option<String>,
    /// `ThreadExternalDiameter`: for a tapered pipe size, the pipe's outside diameter.
    pub external_diameter: Option<f64>,
    /// `OutsideEffectiveThreadLength`; 0 for a straight pipe size.
    pub outside_length: Option<f64>,
    /// `InsideEffectiveThreadLength`; 0 for a straight pipe size.
    pub inside_length: Option<f64>,
    /// `ThreadHeight`; 0 for a straight pipe size.
    pub height: Option<f64>,
    /// `ThreadLocation`: [`THREAD_LOCATION_INSIDE`] for an internal thread.
    pub location: Option<i64>,
    /// `ThreadOffset`.
    pub offset: Option<f64>,
    /// `ThreadTaperAngle`, in radians. It reads the same for every thread.
    pub taper_angle_rad: Option<f64>,
}

impl ThreadRead {
    /// Whether the size read back is a tapered pipe thread.
    #[must_use]
    pub fn is_tapered_pipe(&self) -> bool {
        self.family == Some(ThreadFamily::TaperedPipe)
    }
}

impl Thread {
    /// Whether the thread ends above the bottom of a hole of `extent`: a thread depth shorter
    /// than the hole's depth. Never for a through-all or through-next hole, which has no
    /// calculated volume anyway.
    #[must_use]
    pub fn stops_short(&self, extent: HoleExtent) -> bool {
        match (self.depth, extent) {
            (ThreadDepth::Finite(thread), HoleExtent::Finite { depth, .. }) => {
                thread + TOLERANCE_M < depth
            }
            (ThreadDepth::Finite(_), HoleExtent::ThroughAll | HoleExtent::ThroughNext)
            | (ThreadDepth::Full, _) => false,
        }
    }
}
