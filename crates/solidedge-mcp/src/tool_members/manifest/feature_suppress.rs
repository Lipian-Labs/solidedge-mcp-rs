// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_feature_suppress`, from `backend/com/modeling/suppress.rs` and the
//! helper of `backend/com/variables.rs` that reads an entry's name, and the arguments of
//! `live/suppress.rs` (`FeatureSuppressArgs`).
//!
//! # The types
//!
//! The tool finds the feature by name in `Model.Features`, the collection of every feature of
//! a model, and changes it through its suppress variable. So two types are listed:
//!
//! - `Features`: `Count` and `Item`, to find the feature.
//! - `SuppressVariable`: the feature's suppress variable. `suppressed` puts `Value` (1 or 0),
//!   `formula` puts `Formula` (an empty one is sent as a `Value` put, which removes the
//!   formula), and `name` puts `VariableTableName`. `UnitsType`, `DisplayName` and `Name` are
//!   read.
//!
//! The feature itself is of any kind, and the tool reads `Name`, `Suppress`, `Status` and
//! `SuppressVariable` on it late-bound, under the label `Feature`. The index has no type for a
//! feature of any kind: each kind (`ExtrudedProtrusion`, `Hole` and so on) has those four
//! members of its own. Listing one kind would count the options of that kind, which are not
//! this tool's, and listing every kind would count each of the four members once per kind. So
//! no feature type is listed and the four reads are in no count.
//!
//! In the index `Features` also holds the six adds of two collections of weld features of an
//! assembly, which it groups under this name. They are marked not applicable.
//!
//! Not applicable besides: what every object and collection has, the member that tells the
//! kinds of table entry apart, and `IsSuppressVariable`, which every suppress variable
//! answers the same.
//!
//! Left unlisted, so they count as missing, all on `SuppressVariable`: its own `Suppress`
//! (not measured; putting `Suppress` on the feature removes a formula), `GetFeature`,
//! `Delete`, `Properties`, the range (`SetRange`, `GetRange`), the value as text (`SetValue`,
//! `GetValue`) and exposure (`Expose`, `ExposeName`).
//!
//! Types left out though the code touches them: the part document, `Models` (only `Count` and
//! `Item`, to reach the first model) and `Model`; the variable table and its entries, which
//! the tool reads with the code of `se_variable_set` (its manifest lists them); and what the
//! re-read after a change reads, as for the feature tools: the body and its volume, the
//! feature list and the window and view the tool frames.

use super::Mark::{NotApplicable, Offered, Used};
use super::reasons::ENTRY_KIND;
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_feature_suppress` is in.
const PART: &str = "SolidEdgePart";

/// The reason given for the adds the index lists under `Features`.
const WELD_ADDS: &str =
    "adds a weld feature of an assembly; of another collection the index puts under this name";
/// The reason given for the member that says whether a variable is a suppress variable.
const ALWAYS_ONE: &str = "says whether an entry is a suppress variable; this one always is";

/// `Model.Features`: every feature of a model.
const FEATURES: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Features",
    members: &[
        ("Count", Used),
        ("Item", Used),
        ("AddFinite", NotApplicable(WELD_ADDS)),
        ("AddFromTo", NotApplicable(WELD_ADDS)),
        ("AddThroughAll", NotApplicable(WELD_ADDS)),
        ("AddFiniteByKeyPoint", NotApplicable(WELD_ADDS)),
        ("AddFiniteMulti", NotApplicable(WELD_ADDS)),
        ("AddFiniteByKeyPointMulti", NotApplicable(WELD_ADDS)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// The suppress variable of a feature.
const SUPPRESS_VARIABLE: TypeManifest = TypeManifest {
    library: PART,
    type_name: "SuppressVariable",
    members: &[
        ("Value", Offered("suppressed")),
        ("Formula", Offered("formula")),
        ("VariableTableName", Offered("name")),
        ("UnitsType", Used),
        ("DisplayName", Used),
        ("Name", Used),
        ("Type", NotApplicable(ENTRY_KIND)),
        ("IsSuppressVariable", NotApplicable(ALWAYS_ONE)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_feature_suppress`.
pub(super) const SE_FEATURE_SUPPRESS: ToolManifest = ToolManifest {
    tool: "se_feature_suppress",
    types: &[FEATURES, SUPPRESS_VARIABLE],
};

#[cfg(test)]
mod tests;
