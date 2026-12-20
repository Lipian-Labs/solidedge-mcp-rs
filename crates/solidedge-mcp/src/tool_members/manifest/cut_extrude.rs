// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_cut_extrude`, from `backend/com/modeling/cutout.rs` (the add), the steps
//! of `feature.rs` it shares with the protrusions, the `extent` module (the check after a
//! through-all, through-next or from/to add), the `from_to` module (the planes of a from/to
//! add), the `volume` module (the body read before and after) and `backend/com/features.rs`
//! (the feature list re-read), and the arguments of `live/cutouts.rs` (`CutExtrudeArgs`).
//!
//! `ExtrudedCutouts.AddFinite`, `ExtrudedCutouts.AddThroughAll`,
//! `ExtrudedCutouts.AddThroughNext` and `ExtrudedCutouts.AddFromTo` are chosen by `distance`,
//! `through_all`, `through_next` and `from_plane` with `to_plane`; all but the last take the
//! plane side of `side`. The made feature is not kept: the tool reads the last entry of the
//! ordered feature list, which is that feature, so the five members the list's reader reads
//! are used on `ExtrudedCutout`. After a through-all, through-next or from/to add the tool also
//! reads `Status` and `ExtentType` from the feature the add answered, and calls `Delete` on one
//! that failed.
//!
//! Not applicable: the adds that take several bodies, and on the made feature what any feature
//! offers (topology, display, the feature tree, editing) and `Depth`, which `distance` gives
//! to the add call.
//!
//! Left unlisted, so they count as missing: the other extents (to a key point, a second
//! direction), offsets from a face, draft and crown treatments, several profiles at once, the
//! profile side (the tool always cuts the inside of the profile) and the extent side of the
//! made feature.
//!
//! Types left out though the code touches them, since every feature tool shares them and
//! `se_hole` leaves them out too: the part document (`Models`, `DesignEdgebarFeatures`),
//! `Models` (only `Count` and `Item`: a cut adds nothing through it), `Model` (the feature
//! collection, the body and its volume), `Body`, `Shells`, `EdgebarFeatures`, the window and
//! view the tool frames, and the sketch's `Profile`, whose `Visible` is put to false. Also
//! `RefPlanes` and `RefPlane` (a base plane of a from/to extent, fetched as `se_sketch` fetches
//! its plane, which leaves them out too).

use super::Mark::{NotApplicable, Offered, Used};
use super::reasons::{
    DEPTH_GIVEN, DISPLAY, EDITING, FEATURE_QUERY, MULTI_BODY, SUPPRESSION, TOPOLOGY, TREE_EDIT,
};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_cut_extrude` is in.
const PART: &str = "SolidEdgePart";

/// `Model.ExtrudedCutouts`: the extruded cutouts of a model.
const EXTRUDED_CUTOUTS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ExtrudedCutouts",
    members: &[
        ("AddFinite", Offered("distance")),
        ("AddThroughAll", Offered("through_all")),
        ("AddThroughNext", Offered("through_next")),
        ("AddFromTo", Offered("from_plane")),
        ("AddFiniteMultiBody", NotApplicable(MULTI_BODY)),
        ("AddFromToMultiBody", NotApplicable(MULTI_BODY)),
        ("AddThroughAllMultiBody", NotApplicable(MULTI_BODY)),
        ("AddFiniteByKeyPointMultiBody", NotApplicable(MULTI_BODY)),
        ("AddMultiBody", NotApplicable(MULTI_BODY)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One extruded cutout.
const EXTRUDED_CUTOUT: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ExtrudedCutout",
    members: &[
        ("Name", Used),
        ("Type", Used),
        ("Status", Used),
        ("Suppress", Used),
        ("ModelingModeType", Used),
        ("ExtentType", Used),
        ("Delete", Used),
        ("Depth", NotApplicable(DEPTH_GIVEN)),
        ("GetStatusEx", NotApplicable(FEATURE_QUERY)),
        ("Edges", NotApplicable(TOPOLOGY)),
        ("Faces", NotApplicable(TOPOLOGY)),
        ("FacesByRay", NotApplicable(TOPOLOGY)),
        ("Range", NotApplicable(TOPOLOGY)),
        ("TopCap", NotApplicable(TOPOLOGY)),
        ("BottomCap", NotApplicable(TOPOLOGY)),
        ("SideFaces", NotApplicable(TOPOLOGY)),
        ("TopCaps", NotApplicable(TOPOLOGY)),
        ("BottomCaps", NotApplicable(TOPOLOGY)),
        ("SuppressVariable", NotApplicable(SUPPRESSION)),
        ("ShowDimensions", NotApplicable(DISPLAY)),
        ("Visible", NotApplicable(DISPLAY)),
        ("SetStyle", NotApplicable(DISPLAY)),
        ("GetStyle", NotApplicable(DISPLAY)),
        ("Reorder", NotApplicable(TREE_EDIT)),
        ("RollToFeature", NotApplicable(TREE_EDIT)),
        ("Profile", NotApplicable(EDITING)),
        ("GetProfiles", NotApplicable(EDITING)),
        ("SetProfiles", NotApplicable(EDITING)),
        ("GetDimensions", NotApplicable(EDITING)),
        ("ConvertToProtrusion", NotApplicable(EDITING)),
        ("GetBodyArray", NotApplicable(MULTI_BODY)),
        ("SetBodyArray", NotApplicable(MULTI_BODY)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_cut_extrude`.
pub(super) const SE_CUT_EXTRUDE: ToolManifest =
    ToolManifest { tool: "se_cut_extrude", types: &[EXTRUDED_CUTOUTS, EXTRUDED_CUTOUT] };

#[cfg(test)]
mod tests;
