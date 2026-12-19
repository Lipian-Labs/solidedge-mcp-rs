// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Arcs2d` in the manifest of `se_sketch`.

use super::reasons::SUPPORT;
use crate::tool_members::manifest::Mark::{NotApplicable, Offered};
use crate::tool_members::manifest::{BOOKKEEPING, COLLECTION, TypeManifest};

/// `Profile.Arcs2d`: the arcs of a profile. `elements` gives the centre, start and end of
/// each arc.
pub(super) const ARCS_2D: TypeManifest = TypeManifest {
    library: SUPPORT,
    type_name: "Arcs2d",
    members: &[
        ("AddByCenterStartEnd", Offered("elements")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};
