// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Circles2d` in the manifest of `se_sketch`.

use super::reasons::SUPPORT;
use crate::tool_members::manifest::Mark::{NotApplicable, Offered};
use crate::tool_members::manifest::{BOOKKEEPING, COLLECTION, TypeManifest};

/// `Profile.Circles2d`: the circles of a profile. `elements` gives the centre and radius
/// of each circle.
pub(super) const CIRCLES_2D: TypeManifest = TypeManifest {
    library: SUPPORT,
    type_name: "Circles2d",
    members: &[
        ("AddByCenterRadius", Offered("elements")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
