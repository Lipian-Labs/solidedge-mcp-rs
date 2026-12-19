// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Lines2d` in the manifest of `se_sketch`.

use super::reasons::SUPPORT;
use crate::tool_members::manifest::Mark::{NotApplicable, Offered};
use crate::tool_members::manifest::{BOOKKEEPING, COLLECTION, TypeManifest};

/// `Profile.Lines2d`: the lines of a profile. `elements` gives the two ends of each line (the
/// line of `axis` is added the same way).
pub(super) const LINES_2D: TypeManifest = TypeManifest {
    library: SUPPORT,
    type_name: "Lines2d",
    members: &[
        ("AddBy2Points", Offered("elements")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
