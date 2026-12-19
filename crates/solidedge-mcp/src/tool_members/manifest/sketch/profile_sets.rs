// SPDX-License-Identifier: MIT OR Apache-2.0
//! `ProfileSets` in the manifest of `se_sketch`.

use super::reasons::PART;
use crate::tool_members::manifest::Mark::{NotApplicable, Used};
use crate::tool_members::manifest::{BOOKKEEPING, COLLECTION, TypeManifest};

/// `PartDocument.ProfileSets`: the profile sets of a part. The tool adds one for each sketch.
pub(super) const PROFILE_SETS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ProfileSets",
    members: &[
        ("Add", Used),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
