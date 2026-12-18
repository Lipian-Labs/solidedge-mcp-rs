// SPDX-License-Identifier: MIT OR Apache-2.0
//! The material libraries as Solid Edge answers them. The library files are binary, so they are
//! read through Solid Edge's material table (`Application.GetMaterialTable()`), never from disk:
//! the library names, each library's material names, and each material's density (property
//! 23). Measured on Solid Edge 2026: a material with no density answers 0.0; an empty library
//! answers a count of 0 and no array.

/// The material property number of the density.
pub const DENSITY_PROPERTY: i64 = 23;

/// One library as read.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryRead {
    /// Its materials were listed.
    Read {
        /// How many materials it holds.
        materials: usize,
        /// The names of those whose density is 0 or not a positive number.
        without_density: Vec<String>,
        /// The names of those whose density Solid Edge refused to give.
        unreadable: Vec<String>,
    },
    /// Solid Edge refused to list it; the reason.
    Unreadable {
        /// Why, as a phrase.
        reason: String,
    },
}

/// One material library.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialLibrary {
    /// Its name.
    pub name: String,
    /// What was read of it.
    pub read: LibraryRead,
}

/// The material libraries.
#[derive(Debug, Clone, PartialEq)]
pub enum MaterialsRead {
    /// The libraries, in Solid Edge's order.
    Read {
        /// Each library.
        libraries: Vec<MaterialLibrary>,
    },
    /// The material table or its library list could not be read; the reason.
    Unreadable {
        /// Why, as a phrase.
        reason: String,
    },
}

/// Whether a density value counts as set: a finite number above zero.
#[must_use]
pub fn has_density(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
