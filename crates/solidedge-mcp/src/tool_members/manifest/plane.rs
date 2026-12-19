// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_plane`, from `backend/com/modeling/plane.rs` (the add, the read-backs,
//! the name and the delete of a plane that read back wrong), and the arguments of
//! `live/planes.rs` (`PlaneArgs`).
//!
//! The tool adds one kind of plane: parallel to another, at a distance
//! (`RefPlanes.AddParallelByDistance`). `offset` gives the distance and, by its sign, the
//! side, so the add is offered by `offset`. The parent (`from`), the two pivot arguments left
//! out and `local`, always false, are arguments of that add, not members, so they do not show
//! in the counts. `RefPlanes.Count` is read before and after the add, and `RefPlanes.Item`
//! gives a base plane as parent.
//!
//! The tool looks at the new plane itself: it reads `Name`, `Status` and `Global`, and calls
//! `Delete` on a plane that does not read back as a real one. `Name` is put from `name`, so it
//! is offered by that argument.
//!
//! Not applicable: on the made plane, what any feature of the tree offers (display, the tree,
//! queries of where it lies), the other names Solid Edge keeps for it, and the members that
//! only say something about another kind of plane.
//!
//! Left unlisted, so they count as missing: the other adds (by angle, tangent to a face,
//! normal to a curve, through three points, mid plane) and, on the made plane, resizing it.
//!
//! Types left out though the code touches them: the part document (`RefPlanes`, and `Name` to
//! tell a closed document).

use super::Mark::{NotApplicable, Offered, Used};
use super::models::PART;
use super::reasons::{DISPLAY, FEATURE_QUERY, TREE_EDIT};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The reason given for the members that say where a made plane lies.
const PLACEMENT_QUERY: &str = "a query of where the plane lies; the tool answers what was asked";
/// The reason given for the members that belong to another kind of plane.
const OTHER_PLANE: &str = "of an angled or tangent plane; the tool makes parallel planes";
/// The reason given for the kind of the plane.
const KIND: &str = "the kind of plane; the tool makes one kind";
/// The reason given for the feature groups of the collection.
const GROUPS: &str = "the feature groups of the tree; not an option of a plane";

/// `PartDocument.RefPlanes`: the reference planes of a part, and the ways to add one.
const REF_PLANES: TypeManifest = TypeManifest {
    library: PART,
    type_name: "RefPlanes",
    members: &[
        ("AddParallelByDistance", Offered("offset")),
        ("Count", Used),
        ("Item", Used),
        ("FeatureGroups", NotApplicable(GROUPS)),
        ("_NewEnum", NotApplicable(COLLECTION)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
    ],
};

/// `RefPlane`: the plane the add makes.
const REF_PLANE: TypeManifest = TypeManifest {
    library: PART,
    type_name: "RefPlane",
    members: &[
        ("Name", Offered("name")),
        ("Status", Used),
        ("Global", Used),
        ("Delete", Used),
        ("GetStatusEx", NotApplicable(FEATURE_QUERY)),
        ("ModelingModeType", NotApplicable(FEATURE_QUERY)),
        ("RefPlaneType", NotApplicable(KIND)),
        ("Type", NotApplicable(KIND)),
        ("ParentPlane", NotApplicable(PLACEMENT_QUERY)),
        ("GetParentPlaneIDs", NotApplicable(PLACEMENT_QUERY)),
        ("GetNormal", NotApplicable(PLACEMENT_QUERY)),
        ("GetReferenceDirection", NotApplicable(PLACEMENT_QUERY)),
        ("GetRootPoint", NotApplicable(PLACEMENT_QUERY)),
        ("PivotLine", NotApplicable(OTHER_PLANE)),
        ("TangentAngle", NotApplicable(OTHER_PLANE)),
        ("Visible", NotApplicable(DISPLAY)),
        ("Style", NotApplicable(DISPLAY)),
        ("Reorder", NotApplicable(TREE_EDIT)),
        ("RollToFeature", NotApplicable(TREE_EDIT)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_plane`.
pub(super) const SE_PLANE: ToolManifest =
    ToolManifest { tool: "se_plane", types: &[REF_PLANES, REF_PLANE] };

#[cfg(test)]
mod tests;
