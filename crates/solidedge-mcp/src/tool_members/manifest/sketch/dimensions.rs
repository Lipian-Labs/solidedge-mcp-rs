// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Dimensions` in the manifest of `se_sketch`.

use super::reasons::SUPPORT;
use crate::tool_members::manifest::Mark::{NotApplicable, Used};
use crate::tool_members::manifest::{BOOKKEEPING, COLLECTION, TypeManifest};

/// The reason given for the default that makes new dimensions driving.
const EACH_DRIVEN: &str =
    "a default for new dimensions; the tool makes each one driving through `Dimension.Constraint`";
/// The reason given for the style new dimensions get.
const STYLE: &str = "the style of new dimensions; how they are shown, not what they drive";

/// `Profile.Dimensions`: the dimensions of a profile. The tool works out which dimensions a
/// sketch needs from its geometry (see `backend/constraints.rs`), so the five adds are used;
/// `dimension_names` only names the dimensions made, on `Dimension`.
pub(super) const DIMENSIONS: TypeManifest = TypeManifest {
    library: SUPPORT,
    type_name: "Dimensions",
    members: &[
        ("AddLength", Used),
        ("AddCircularDiameter", Used),
        ("AddRadius", Used),
        ("AddDistanceBetweenObjects", Used),
        ("AddAngleBetweenObjects", Used),
        ("Constraint", NotApplicable(EACH_DRIVEN)),
        ("Style", NotApplicable(STYLE)),
        ("ClearStyle", NotApplicable(STYLE)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
