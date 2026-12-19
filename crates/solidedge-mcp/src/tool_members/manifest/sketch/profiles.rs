// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Profiles` in the manifest of `se_sketch`.

use super::reasons::PART;
use crate::tool_members::manifest::Mark::{NotApplicable, Offered};
use crate::tool_members::manifest::{BOOKKEEPING, COLLECTION, TypeManifest};

/// `ProfileSet.Profiles`: the profiles of a profile set. The tool adds one, on the base
/// reference plane `plane` names.
pub(super) const PROFILES: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Profiles",
    members: &[
        ("Add", Offered("plane")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
