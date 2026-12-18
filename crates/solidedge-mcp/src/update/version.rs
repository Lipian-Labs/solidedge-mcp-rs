// SPDX-License-Identifier: MIT OR Apache-2.0
//! Release versions: `X.Y.Z` as three numbers, and the release tag `vX.Y.Z`.
//!
//! No pre-release or build suffix is understood (the installer refuses them too), and a number
//! with a leading zero is refused, so a version always prints back as the text it came from.
//! A tag that does not parse is never taken as newer.

use std::cmp::Ordering;
use std::fmt;

/// How many numbers a version has.
const PARTS: usize = 3;

/// A version `major.minor.patch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
}

impl Version {
    /// Parses `X.Y.Z`: three numbers of digits only, no leading zero (but `0` itself).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut numbers = [0_u64; PARTS];
        let mut parts = text.split('.');
        for slot in &mut numbers {
            *slot = number(parts.next()?)?;
        }
        if parts.next().is_some() {
            return None;
        }
        let [major, minor, patch] = numbers;
        Some(Self { major, minor, patch })
    }

    /// Parses a release tag `vX.Y.Z`.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        tag.strip_prefix('v').and_then(Self::parse)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One number of a version.
fn number(text: &str) -> Option<u64> {
    let digits_only = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let leading_zero = text.len() > 1 && text.starts_with('0');
    if !digits_only || leading_zero {
        return None;
    }
    text.parse().ok()
}

/// How the running version stands against the latest release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The running version is the latest release.
    UpToDate,
    /// The latest release is newer than the running version.
    Newer,
    /// The running version is newer than the latest release (a development build).
    Older,
}

impl Standing {
    /// Compares the running version with the latest release.
    #[must_use]
    pub fn of(running: Version, latest: Version) -> Self {
        match latest.cmp(&running) {
            Ordering::Equal => Self::UpToDate,
            Ordering::Greater => Self::Newer,
            Ordering::Less => Self::Older,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn three_numbers_parse_and_print_back() {
        for text in ["0.0.0", "0.1.0", "1.2.3", "10.20.30", "255.255.65535"] {
            assert_eq!(v(text).to_string(), text);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "+1.2.3",
            "1.2.3-rc1",
            "1.2.3+build",
            " 1.2.3",
            "1..3",
            "v1.2.3",
            "99999999999999999999.0.0",
        ] {
            assert_eq!(Version::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn tags_need_the_v() {
        assert_eq!(Version::from_tag("v1.2.3"), Some(v("1.2.3")));
        assert_eq!(Version::from_tag("1.2.3"), None);
        assert_eq!(Version::from_tag("V1.2.3"), None);
        assert_eq!(Version::from_tag("release-1"), None);
        assert_eq!(Version::from_tag("v1.2.3-beta"), None);
    }

    #[test]
    fn comparison_is_by_number_not_by_text() {
        let table = [
            ("0.1.0", "0.1.0", Standing::UpToDate),
            ("0.1.0", "0.2.0", Standing::Newer),
            ("0.9.0", "0.10.0", Standing::Newer),
            ("1.0.0", "0.99.99", Standing::Older),
            ("0.1.9", "0.1.10", Standing::Newer),
            ("2.0.0", "1.9.9", Standing::Older),
        ];
        for (running, latest, expected) in table {
            assert_eq!(Standing::of(v(running), v(latest)), expected, "{running} vs {latest}");
        }
    }
}
