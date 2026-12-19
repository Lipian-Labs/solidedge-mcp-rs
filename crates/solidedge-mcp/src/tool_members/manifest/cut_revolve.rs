// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_cut_revolve`, from `backend/com/modeling/cutout.rs` (the add), the steps
//! of `feature.rs` it shares with the protrusions, the `volume` module (the body read before
//! and after) and `backend/com/features.rs` (the feature list re-read), and the arguments of
//! `live/cutouts.rs` (`CutRevolveArgs`, which is `RevolveArgs` of `live/modeling.rs`).
//!
//! `RevolvedCutouts.AddFinite` takes the sketch's axis, `angle_deg` and the plane side of
//! `side`. The made feature is not kept: the tool reads the last entry of the ordered feature
//! list, which is that feature, so the five members the list's reader reads are used on
//! `RevolvedCutout`.
//!
//! Not applicable: the adds of synchronous modeling and the ones that take several bodies, and
//! on the made feature what any feature offers (topology, display, the feature tree, editing)
//! and `Angle`, which `angle_deg` gives to the add call.
//!
//! Left unlisted, so they count as missing: the full add with an extent per direction
//! (`RevolvedCutouts.Add`), the angle to a key point, several profiles at once, and on the made
//! feature its axis, the profile side (the tool always cuts the inside of the profile), the
//! extent side and type and the extent of each direction.
//!
//! Types left out though the code touches them, since every feature tool shares them and
//! `se_hole` leaves them out too: the part document (`Models`, `DesignEdgebarFeatures`),
//! `Models` (only `Count` and `Item`: a cut adds nothing through it), `Model` (the feature
//! collection, the body and its volume), `Body`, `Shells`, `EdgebarFeatures`, the window and
//! view the tool frames, and the sketch's `Profile`, whose `Visible` is put to false. The axis
//! is made by `se_sketch` (`Profile.SetAxisOfRevolution`), not by this tool.

use super::Mark::{NotApplicable, Offered, Used};
use super::reasons::{
    ANGLE_GIVEN, DISPLAY, EDITING, FEATURE_QUERY, MULTI_BODY, SUPPRESSION, SYNCHRONOUS, TOPOLOGY,
    TREE_EDIT,
};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_cut_revolve` is in.
const PART: &str = "SolidEdgePart";

/// `Model.RevolvedCutouts`: the revolved cutouts of a model.
const REVOLVED_CUTOUTS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "RevolvedCutouts",
    members: &[
        ("AddFinite", Offered("angle_deg")),
        ("AddFiniteSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteByKeyPointSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteMultiSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteByKeyPointMultiSync", NotApplicable(SYNCHRONOUS)),
        ("AddSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteMultiBodySync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteByKeyPointMultiBodySync", NotApplicable(SYNCHRONOUS)),
        ("AddMultiBodySync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteMultiBody", NotApplicable(MULTI_BODY)),
        ("AddFiniteByKeyPointMultiBody", NotApplicable(MULTI_BODY)),
        ("AddMultiBody", NotApplicable(MULTI_BODY)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One revolved cutout.
const REVOLVED_CUTOUT: TypeManifest = TypeManifest {
    library: PART,
    type_name: "RevolvedCutout",
    members: &[
        ("Name", Used),
        ("Type", Used),
        ("Status", Used),
        ("Suppress", Used),
        ("ModelingModeType", Used),
        ("Angle", NotApplicable(ANGLE_GIVEN)),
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
        ("Delete", NotApplicable(EDITING)),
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

/// The manifest of `se_cut_revolve`.
pub(super) const SE_CUT_REVOLVE: ToolManifest =
    ToolManifest { tool: "se_cut_revolve", types: &[REVOLVED_CUTOUTS, REVOLVED_CUTOUT] };

#[cfg(test)]
mod tests;
