// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_variable_set`, from `backend/com/modeling/variable.rs`, its parts
//! `variable/marks.rs` (exposure and comment) and `variable/limits.rs` (limit), and the helpers
//! of `backend/com/variables.rs` they call (the query's arguments, an entry's name and whether
//! it is exposed), and the arguments of `live/variable_set.rs` (`VariableSetArgs`).
//!
//! # The types, as the index has them
//!
//! - `Variables`, in `SolidEdgeFramework`: the variable table of a document.
//! - `VariableList`, in `SolidEdgeFramework`: what `Variables.Query` answers, the entries the
//!   variable table shows (variables and dimensions).
//! - `variable`, in `SolidEdgeFramework`, written with a small letter there: one variable.
//! - `Dimension`, in `SolidEdgeFrameworkSupport`: one dimension. A named dimension is an entry
//!   of the table too, and `Variables.Translate` answers it for its name.
//!
//! All four are listed. The code labels every entry `Variable`, whichever of the two it is, and
//! the list's `Count` and `Item` as those of `Variables`. The table of `Dimension` is in the
//! `dimension` module.
//!
//! # The marks
//!
//! A value or a formula is never put on an entry. A new name goes through `Variables.Add(name,
//! formula, units type)`, so `Add` is offered by `name`; an existing one through
//! `Variables.Edit(name, formula)`, offered by `formula` (a `value` is sent as formula text too,
//! such as `2 in`). On the entry, `Formula` and `Value` are what `formula` and `value` set and are
//! read back, so they are offered, as `se_hole` offers a size through the member that holds it.
//! `UnitsType` of a new variable is what `units` gives to `Add`, so it is offered on `variable`; a
//! dimension is never added here, so on `Dimension` it is only read (to refuse units that do not
//! suit). `DisplayName` and `Name` are read for every entry's name.
//!
//! What is put on an entry, a variable or a dimension alike: `Expose` by `expose`,
//! `ExposeName` by `expose_name`, and `SetComment` is called by `comment`, so the three are
//! offered. `GetComment` reads the comment back and is used. `Expose` and `ExposeName` are
//! also read on the other entries before an exposed name is put, since Solid Edge raises a
//! message box for a name that is in use.
//!
//! The limit of a variable (`variable/limits.rs`): `SetValueRangeValues` is offered by `min`
//! (with `max`, `min_exclusive` and `max_exclusive`), `SetValueDiscreteValues` by `allowed`
//! and `ClearLimitsOrDiscreteValues` by `clear_limit`. `HasVariableLimit`,
//! `GetValueRangeValues` and `GetValueDiscreteValues` read the limit before the change and back
//! after it, and `GetValueOutOfRange` tells an entry its limit held back; they are used. A
//! named dimension has no `HasVariableLimit` and its limits were not measured, so the tool puts
//! none on it and nothing of the limit is listed on `Dimension`.
//!
//! Not applicable: what every object and collection has, the member that tells the kinds of
//! entry apart, `IsSuppressVariable`, and `GetRange` (the range as formatted text).
//!
//! Left unlisted, so they count as missing: on `Variables`, the clipboard members (a link to
//! another document is pasted), renaming (`PutName`) and the look-ups by object or name; on
//! the list, `Add` and `Remove`; on `variable`, renaming (`VariableTableName`), the other ways
//! to set and read a range or a list (not measured), links to other documents, deleting, the
//! read only flag, and the other ways to read and set a value.
//!
//! Types left out though the code touches them: the document (`Variables`, `Models`,
//! `DesignEdgebarFeatures`), and what the re-read after a change reads, as for the feature
//! tools: `Models`, `Model`, the body and its volume, the feature list and its entries'
//! `Status` and `Name`, and the window and view the tool frames.

use super::Mark::{NotApplicable, Offered, Used};
use super::reasons::{ENTRY_KIND, SUPPRESSION};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The table of `Dimension`.
mod dimension;

/// The library of the variable table and its variables.
const FRAMEWORK: &str = "SolidEdgeFramework";
/// The reason given for the range as formatted text.
const RANGE_TEXT: &str = "the range as formatted text; the tool reads GetValueRangeValues";

/// `Document.Variables`: the variable table.
const VARIABLES: TypeManifest = TypeManifest {
    library: FRAMEWORK,
    type_name: "Variables",
    members: &[
        ("Query", Used),
        ("Count", Used),
        ("Item", Used),
        ("Translate", Used),
        ("Add", Offered("name")),
        ("Edit", Offered("formula")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// What `Variables.Query` answers: the entries of the variable table.
const VARIABLE_LIST: TypeManifest = TypeManifest {
    library: FRAMEWORK,
    type_name: "VariableList",
    members: &[("Count", Used), ("Item", Used), ("_NewEnum", NotApplicable(COLLECTION))],
};

/// One variable.
const VARIABLE: TypeManifest = TypeManifest {
    library: FRAMEWORK,
    type_name: "variable",
    members: &[
        ("Formula", Offered("formula")),
        ("Value", Offered("value")),
        ("UnitsType", Offered("units")),
        ("Expose", Offered("expose")),
        ("ExposeName", Offered("expose_name")),
        ("SetComment", Offered("comment")),
        ("GetComment", Used),
        ("SetValueRangeValues", Offered("min")),
        ("SetValueDiscreteValues", Offered("allowed")),
        ("ClearLimitsOrDiscreteValues", Offered("clear_limit")),
        ("HasVariableLimit", Used),
        ("GetValueRangeValues", Used),
        ("GetValueDiscreteValues", Used),
        ("GetValueOutOfRange", Used),
        ("DisplayName", Used),
        ("Name", Used),
        ("GetRange", NotApplicable(RANGE_TEXT)),
        ("Type", NotApplicable(ENTRY_KIND)),
        ("IsSuppressVariable", NotApplicable(SUPPRESSION)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_variable_set`.
pub(super) const SE_VARIABLE_SET: ToolManifest = ToolManifest {
    tool: "se_variable_set",
    types: &[VARIABLES, VARIABLE_LIST, VARIABLE, dimension::DIMENSION],
};

#[cfg(test)]
mod tests;
