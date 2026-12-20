// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Relations2d` in the manifest of `se_sketch`.

use super::reasons::SUPPORT;
use crate::tool_members::manifest::Mark::{NotApplicable, Offered, Used};
use crate::tool_members::manifest::{COLLECTION, TypeManifest};

/// `Profile.Relations2d`: the relations of a profile. The tool works nine kinds out from the
/// geometry it was given (see `backend/constraints.rs`), so they are used, and fixes the two
/// construction lines of a sketch on an angled plane; only the pairs of `equal` come from the
/// caller. The type has no `Application` or `Parent`.
pub(super) const RELATIONS_2D: TypeManifest = TypeManifest {
    library: SUPPORT,
    type_name: "Relations2d",
    members: &[
        ("AddKeypoint", Used),
        ("AddHorizontal", Used),
        ("AddVertical", Used),
        ("AddParallel", Used),
        ("AddPerpendicular", Used),
        ("AddConcentric", Used),
        ("AddTangent", Used),
        ("AddPointOn", Used),
        ("AddColinear", Used),
        ("AddFix", Used),
        ("AddEqual", Offered("equal")),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
