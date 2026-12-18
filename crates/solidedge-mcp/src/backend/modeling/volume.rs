// SPDX-License-Identifier: MIT OR Apache-2.0
//! How a body's volume was read (issue 63).
//!
//! The modeling tools compute the volume at a high accuracy. When Solid Edge refuses that
//! computation they read `Body.Volume` instead, which is approximate on curved faces (measured
//! on Solid Edge 2026: 0.09904759 against the exact 0.09904438 in^3 on a beveled hex bolt), and
//! the texts say so after each volume.

/// How a body's volume was read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VolumeAccuracy {
    /// Computed at the high accuracy the modeling tools ask for; also when nothing was read.
    #[default]
    Accurate,
    /// Read from `Body.Volume`, which is approximate on curved faces.
    Approximate,
}

impl VolumeAccuracy {
    /// The accuracy of a result built from two readings: approximate when either is.
    #[must_use]
    pub fn with(self, other: Self) -> Self {
        if self == Self::Approximate || other == Self::Approximate {
            Self::Approximate
        } else {
            Self::Accurate
        }
    }

    /// The words shown after a volume: nothing for an accurate one, " (approximate)" for an
    /// approximate one.
    #[must_use]
    pub fn note(self) -> &'static str {
        match self {
            Self::Accurate => "",
            Self::Approximate => " (approximate)",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::VolumeAccuracy::{Accurate, Approximate};

    #[test]
    fn one_approximate_reading_makes_the_result_approximate() {
        assert_eq!(Accurate.with(Accurate), Accurate);
        assert_eq!(Accurate.with(Approximate), Approximate);
        assert_eq!(Approximate.with(Accurate), Approximate);
        assert_eq!(Approximate.with(Approximate), Approximate);
    }

    #[test]
    fn only_an_approximate_volume_carries_a_note() {
        assert_eq!(Accurate.note(), "");
        assert_eq!(Approximate.note(), " (approximate)");
    }
}
