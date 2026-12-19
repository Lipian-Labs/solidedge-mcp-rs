// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifests: for each modeling tool, the API types it drives and what it does with each
//! member it lists. Plain data, written by hand from the tool's source.
//!
//! A member is [`Mark::Used`] when the tool's code reads, puts or calls it on its own,
//! [`Mark::Offered`] when its value (or the choice of it) comes straight from one tool argument,
//! and [`Mark::NotApplicable`] when it clearly is not an option of the tool, with the reason.
//! A member the manifest does not list counts as missing.

/// Checks the manifests of the feature tools share (test code only).
#[cfg(test)]
mod checks;
mod cut_extrude;
mod cut_revolve;
mod extrude;
mod feature_suppress;
mod hole;
mod models;
mod plane;
mod reasons;
mod revolve;
mod sketch;
mod sweep;
mod variable_set;

/// What a tool does with one member of a type it drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The tool's code uses the member itself.
    Used,
    /// The member is set from the tool argument named here.
    Offered(&'static str),
    /// The member is not an option of the tool, for the reason given here.
    NotApplicable(&'static str),
}

/// One API type a tool drives, and the members it lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeManifest {
    /// The type library, e.g. `SolidEdgePart`.
    pub library: &'static str,
    /// The type's name in that library.
    pub type_name: &'static str,
    /// The members listed, each with its mark.
    pub members: &'static [(&'static str, Mark)],
}

/// One tool and the types it drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolManifest {
    /// The tool's name, e.g. `se_hole`.
    pub tool: &'static str,
    /// The types it drives, in the order the report shows them.
    pub types: &'static [TypeManifest],
}

/// Every manifest, in the order the report shows them.
pub const TOOLS: &[&ToolManifest] = &[
    &hole::SE_HOLE,
    &extrude::SE_EXTRUDE,
    &cut_extrude::SE_CUT_EXTRUDE,
    &revolve::SE_REVOLVE,
    &cut_revolve::SE_CUT_REVOLVE,
    &sketch::SE_SKETCH,
    &sweep::SE_SWEEP,
    &variable_set::SE_VARIABLE_SET,
    &feature_suppress::SE_FEATURE_SUPPRESS,
    &plane::SE_PLANE,
];

/// The reason given for the members every object of the API has.
const BOOKKEEPING: &str = "every object has it; read by the generic tools";

/// The reason given for the members every collection of the API has.
const COLLECTION: &str = "every collection has it; read by the generic tools";
