// SPDX-License-Identifier: MIT OR Apache-2.0
//! The locations `se_data_files` reads with `Application.GetGlobalParameter(constant, out
//! value)`: a closed list of settings that name a file or a folder (measured on Solid Edge 2026;
//! each answers a path as text, or nothing, and some may refuse).
//!
//! The list is the only way a constant reaches Solid Edge: a request names a [`LocationSet`],
//! never a number. The system information setting (constant 46) holds the user's, the company's
//! and the computer's names, so it is not in the list and is never read.

/// One configured location: the setting's constant and a short label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Location {
    /// The `GetGlobalParameter` constant.
    pub constant: i64,
    /// What it names, in a few plain words.
    pub label: &'static str,
}

/// The constant of the hole database folder.
pub const HOLE_DATABASE_FOLDER: i64 = 498;

/// Every location read, in the order they are shown.
pub const LOCATIONS: [Location; 14] = [
    Location { constant: 53, label: "Admin options file" },
    Location { constant: 23, label: "Folder map file" },
    Location { constant: 24, label: "Search scope file" },
    Location { constant: 51, label: "Template root folder" },
    Location { constant: 443, label: "Template path folder" },
    Location { constant: 260, label: "Link management file" },
    Location { constant: 262, label: "Property seed file" },
    Location { constant: 263, label: "Reports folder" },
    Location { constant: 264, label: "Configuration names file" },
    Location { constant: 265, label: "Material table file" },
    Location { constant: 266, label: "Sheet metal gage table file" },
    Location { constant: 267, label: "Material table folder" },
    Location { constant: 272, label: "External parts list folder" },
    Location { constant: HOLE_DATABASE_FOLDER, label: "Hole database folder" },
];

/// Which of [`LOCATIONS`] a request reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationSet {
    /// None of them.
    None,
    /// Only the hole database folder.
    HoleFolder,
    /// All of them.
    All,
}

impl LocationSet {
    /// The locations of this set, in the order of [`LOCATIONS`].
    #[must_use]
    pub fn list(self) -> Vec<Location> {
        LOCATIONS
            .iter()
            .filter(|location| match self {
                Self::None => false,
                Self::HoleFolder => location.constant == HOLE_DATABASE_FOLDER,
                Self::All => true,
            })
            .copied()
            .collect()
    }
}

/// What Solid Edge answered for one location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocationValue {
    /// A path, trimmed.
    Path(String),
    /// Nothing (empty text, or no value): the setting is not set.
    NotSet,
    /// Solid Edge refused the read, or answered something that is not text; the reason.
    Refused(String),
}

/// One location as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationRead {
    /// Which one.
    pub location: Location,
    /// What Solid Edge answered.
    pub value: LocationValue,
}
