// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_variables`: a document's variable table (variables and dimensions)
//! with each entry's name, kind, value, units type, formula and exposed name.
//!
//! Values are Solid Edge's internal (database) values, not converted to the document's display
//! units; [`units_label`] names the units type from the installed type libraries' unit-type
//! enumeration.

use super::DocumentKind;
use super::properties::{FieldValue, Text};

/// The most entries [`Backend::variables`](super::Backend::variables) scans for a `filter`.
pub const MAX_FILTER_SCAN: usize = 2000;

/// The object type number Solid Edge gives a variable (the type libraries' object-type
/// enumeration).
pub const OBJECT_TYPE_VARIABLE: i64 = 1_984_425_411;
/// The object type number Solid Edge gives a dimension.
pub const OBJECT_TYPE_DIMENSION: i64 = 488_188_096;

/// Where the entries came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableSource {
    /// The variable table's query for every named variable and dimension.
    Query,
    /// The variables collection itself, because the query was not answered: variables only,
    /// unnamed internal ones included, no dimensions.
    Collection,
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableKind {
    /// A variable.
    Variable,
    /// A dimension.
    Dimension,
    /// Another object type number.
    Other(i64),
}

impl VariableKind {
    /// The kind of an object type number.
    #[must_use]
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            OBJECT_TYPE_VARIABLE => Self::Variable,
            OBJECT_TYPE_DIMENSION => Self::Dimension,
            other => Self::Other(other),
        }
    }

    /// "variable", "dimension", or "object type N".
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Variable => "variable".to_owned(),
            Self::Dimension => "dimension".to_owned(),
            Self::Other(n) => format!("object type {n}"),
        }
    }
}

/// One entry of the variable table. `None` fields are unknown.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableInfo {
    /// Its 0-based position in the table.
    pub position: usize,
    /// Variable or dimension.
    pub kind: Option<VariableKind>,
    /// Its display name, or its name when the display name is not answered or empty.
    pub name: Option<Text>,
    /// Its value, in internal units.
    pub value: FieldValue,
    /// Its units type number ([`units_label`]).
    pub units: Option<i64>,
    /// Its formula; empty when it has none.
    pub formula: Option<Text>,
    /// Whether it is exposed as a custom property.
    pub exposed: Option<bool>,
    /// The name it is exposed under (read only when exposed).
    pub expose_name: Option<Text>,
}

/// What [`Backend::variables`](super::Backend::variables) reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableQuery {
    /// The first entry to return, 0-based (among the matches when `filter` is set).
    pub offset: usize,
    /// The most entries to return.
    pub limit: usize,
    /// Only entries whose name holds this, ignoring case; the scan stops after
    /// [`MAX_FILTER_SCAN`] entries.
    pub filter: Option<String>,
}

/// How a filtered read went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterScan {
    /// How many entries were scanned (from the first one).
    pub scanned: usize,
    /// How many of them matched.
    pub matched: usize,
}

/// A window of a document's variable table.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableTable {
    /// Where the entries came from.
    pub source: VariableSource,
    /// How many entries the table has.
    pub total: usize,
    /// The `offset` asked for.
    pub offset: usize,
    /// The entries read. Unfiltered, an entry that could not be read at all is left out, so
    /// positions come from [`VariableInfo::position`], not from the index in this list.
    pub entries: Vec<VariableInfo>,
    /// Where the next window starts: unfiltered, the table position after the window read
    /// (unreadable entries included); filtered, the match after the window.
    pub end: usize,
    /// How many entries could not be read at all: unfiltered, of the window (left out of
    /// `entries`); filtered, of the entries scanned (their names could not be matched).
    pub unreadable: usize,
    /// For a filtered read, what the scan covered.
    pub filter: Option<FilterScan>,
}

/// Whether `se_variables` reads documents of `kind`: part, sheet metal and assembly documents,
/// with their weldment and synchronous kinds. A kind Solid Edge did not answer is tried.
#[must_use]
pub fn reads_variables(kind: Option<DocumentKind>) -> bool {
    match kind {
        None => true,
        Some(kind) => matches!(
            kind,
            DocumentKind::Part
                | DocumentKind::SheetMetal
                | DocumentKind::Assembly
                | DocumentKind::Weldment
                | DocumentKind::WeldmentAssembly
                | DocumentKind::SynchronousPart
                | DocumentKind::SynchronousSheetMetal
                | DocumentKind::SynchronousAssembly
        ),
    }
}

/// The units types 1 to 63 of the installed type libraries' unit-type enumeration, in words.
const UNIT_WORDS: [&str; 63] = [
    "distance",
    "angle",
    "mass",
    "time",
    "temperature",
    "electric charge",
    "luminous intensity",
    "amount of substance",
    "solid angle",
    "angular acceleration",
    "angular momentum",
    "angular velocity",
    "area",
    "body force",
    "coefficient of thermal expansion",
    "density",
    "electrical capacitance",
    "electrical conductance",
    "electrical field strength",
    "electrical inductance",
    "electrical potential",
    "electrical resistance",
    "energy",
    "entropy",
    "film coefficient",
    "force",
    "force per area",
    "force per distance",
    "frequency",
    "heat capacity",
    "heat flux per area",
    "heat flux per distance",
    "heat source",
    "illuminance",
    "linear acceleration",
    "linear per angular",
    "linear velocity",
    "luminous flux",
    "magnetic field strength",
    "magnetic flux",
    "magnetic flux density",
    "mass flow rate",
    "mass moment of inertia",
    "mass per area",
    "mass per length",
    "momentum",
    "per distance",
    "power",
    "quantity of electricity",
    "radiant intensity",
    "rotational stiffness",
    "second moment of area",
    "thermal conductivity",
    "dynamic viscosity",
    "kinematic viscosity",
    "volume",
    "volume flow rate",
    "scalar",
    "torque",
    "energy density",
    "pressure",
    "heat generation",
    "temperature gradient",
];

/// A units type number in words ("distance", "angle", ...), `None` for a number outside the
/// enumeration.
#[must_use]
pub fn units_label(units: i64) -> Option<&'static str> {
    let at = usize::try_from(units).ok()?.checked_sub(1)?;
    UNIT_WORDS.get(at).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_types_have_words() {
        assert_eq!(units_label(1), Some("distance"));
        assert_eq!(units_label(2), Some("angle"));
        assert_eq!(units_label(16), Some("density"));
        assert_eq!(units_label(58), Some("scalar"));
        assert_eq!(units_label(63), Some("temperature gradient"));
        assert_eq!(units_label(0), None);
        assert_eq!(units_label(64), None);
        assert_eq!(units_label(-1), None);
    }

    #[test]
    fn kinds_from_object_types() {
        assert_eq!(VariableKind::from_raw(1_984_425_411), VariableKind::Variable);
        assert_eq!(VariableKind::from_raw(488_188_096).label(), "dimension");
        assert_eq!(VariableKind::from_raw(7).label(), "object type 7");
    }

    #[test]
    fn variable_tables_belong_to_parts_sheet_metal_and_assemblies() {
        for kind in [
            DocumentKind::Part,
            DocumentKind::SheetMetal,
            DocumentKind::Assembly,
            DocumentKind::Weldment,
            DocumentKind::SynchronousAssembly,
        ] {
            assert!(reads_variables(Some(kind)), "{kind:?}");
        }
        assert!(reads_variables(None));
        for kind in [DocumentKind::Draft, DocumentKind::PartViewer, DocumentKind::Other(42)] {
            assert!(!reads_variables(Some(kind)), "{kind:?}");
        }
    }
}
