// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_revolve`, from `backend/com/modeling/feature.rs` (the add), its `volume`
//! module (the body re-read) and `backend/com/features.rs` (the feature list re-read), and the
//! arguments of `live/modeling.rs` (`RevolveArgs`).
//!
//! The first feature of a part goes through `Models.AddFiniteRevolvedProtrusion`, a later one
//! through `RevolvedProtrusions.AddFinite`; both take the sketch's axis, `angle_deg` and the
//! plane side of `side`. `Models.Count` decides which, and `Models.Item` gives the model. The
//! made feature is not kept: the tool reads the last entry of the ordered feature list, which
//! is that feature, so the five members the list's reader reads are used on
//! `RevolvedProtrusion`.
//!
//! The rows of `Models` every tool with a first feature shares are in `models.rs`; the ones
//! here are this tool's own.
//!
//! Not applicable: on `Models`, the other kinds of first feature (the extruded ones too), sheet
//! metal, and the work on whole bodies; on the collection, the adds of synchronous modeling;
//! on the made feature, what any feature offers (topology, display, the feature tree, editing)
//! and `Angle`, which `angle_deg` gives to the add call.
//!
//! Left unlisted, so they count as missing: the full adds with an extent per direction
//! (`Models.AddRevolvedProtrusion`, `RevolvedProtrusions.Add`), the angle to a key point, thin
//! walls, several profiles at once, and on the made feature its axis, the profile side (the
//! tool always sends the same one), the extent side and type, the extent of each direction and
//! the thin wall options.
//!
//! Types left out though the code touches them, since every feature tool shares them and
//! `se_hole` leaves them out too: the part document (`Models`, `DesignEdgebarFeatures`),
//! `Model` (the feature collection, the body and its volume), `Body`, `Shells`,
//! `EdgebarFeatures`, the window and view the tool frames, and the sketch's `Profile`, whose
//! `Visible` is put to false. The axis is made by `se_sketch`
//! (`Profile.SetAxisOfRevolution`), not by this tool.

use super::Mark::{NotApplicable, Offered, Used};
use super::models::first_feature_models;
use super::reasons::{
    ANGLE_GIVEN, DISPLAY, EDITING, FEATURE_QUERY, SUPPRESSION, SYNCHRONOUS, TOPOLOGY, TREE_EDIT,
};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_revolve` is in.
const PART: &str = "SolidEdgePart";

/// The reason given for the first features that are not a revolved sketch.
const OTHER_FEATURE: &str = "another kind of first feature; not a revolved sketch";
/// The reason given for the members that copy, import, simplify, mesh or align bodies.
const BODY_WORK: &str = "works on whole bodies, files or simplified models; it revolves nothing";

/// `PartDocument.Models`: the models of a part, and the first feature of each.
const MODELS: TypeManifest = first_feature_models!(
    other: OTHER_FEATURE,
    bodies: BODY_WORK,
    own: [
        ("Count", Used),
        ("Item", Used),
        ("AddFiniteRevolvedProtrusion", Offered("angle_deg")),
        ("AddFiniteExtrudedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddExtrudedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddExtrudedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
    ]
);

/// `Model.RevolvedProtrusions`: the revolved protrusions of a model.
const REVOLVED_PROTRUSIONS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "RevolvedProtrusions",
    members: &[
        ("AddFinite", Offered("angle_deg")),
        ("AddFiniteSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteByKeyPointSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteMultiSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteByKeyPointMultiSync", NotApplicable(SYNCHRONOUS)),
        ("AddSync", NotApplicable(SYNCHRONOUS)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One revolved protrusion.
const REVOLVED_PROTRUSION: TypeManifest = TypeManifest {
    library: PART,
    type_name: "RevolvedProtrusion",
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
        ("ConvertToCutoutAllowed", NotApplicable(EDITING)),
        ("ConvertToCutout", NotApplicable(EDITING)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_revolve`.
pub(super) const SE_REVOLVE: ToolManifest = ToolManifest {
    tool: "se_revolve",
    types: &[MODELS, REVOLVED_PROTRUSIONS, REVOLVED_PROTRUSION],
};

#[cfg(test)]
mod tests;
