// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_extrude`, from `backend/com/modeling/feature.rs` (the add), its `volume`
//! module (the body re-read) and `backend/com/features.rs` (the feature list re-read), and the
//! arguments of `live/modeling.rs` (`ExtrudeArgs`).
//!
//! The first feature of a part goes through `Models.AddFiniteExtrudedProtrusion`, a later one
//! through `ExtrudedProtrusions.AddFinite`; both take `distance` and the plane side of `side`.
//! `Models.Count` decides which, and `Models.Item` gives the model. The made feature is not
//! kept: the tool reads the last entry of the ordered feature list, which is that feature, so
//! the five members the list's reader reads are used on `ExtrudedProtrusion`.
//!
//! Not applicable: on `Models`, the other kinds of first feature, sheet metal, and the work on
//! whole bodies; on the made feature, what any feature offers (topology, display, the feature
//! tree, editing) and `Depth`, which `distance` gives to the add call.
//!
//! Left unlisted, so they count as missing: the other extents (from and to, through next,
//! through all, to a key point, a second direction), offsets from a face, draft and crown
//! treatments, thin walls, several profiles at once, the profile side (the tool always sends
//! the same one) and the extent side and type of the made feature.
//!
//! Types left out though the code touches them, since every feature tool shares them and
//! `se_hole` leaves them out too: the part document (`Models`, `DesignEdgebarFeatures`),
//! `Model` (the feature collection, the body and its volume), `Body`, `Shells`,
//! `EdgebarFeatures`, the window and view the tool frames, and the sketch's `Profile`, whose
//! `Visible` is put to false.

use super::Mark::{NotApplicable, Offered, Used};
use super::reasons::{
    DEPTH_GIVEN, DISPLAY, EDITING, SUPPRESSION, SYNCHRONOUS, TOPOLOGY, TREE_EDIT,
};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_extrude` is in.
const PART: &str = "SolidEdgePart";

/// The reason given for the first features that are not an extruded sketch.
const OTHER_FEATURE: &str = "another kind of first feature; not an extruded sketch";
/// The reason given for the first features and exports of sheet metal.
const SHEET_METAL: &str = "sheet metal; the tool works on a part";
/// The reason given for the members that copy, import, simplify, mesh or align bodies.
const BODY_WORK: &str = "works on whole bodies, files or simplified models; it extrudes nothing";

/// `PartDocument.Models`: the models of a part, and the first feature of each.
const MODELS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Models",
    members: &[
        ("Count", Used),
        ("Item", Used),
        ("AddFiniteExtrudedProtrusion", Offered("distance")),
        ("AddFiniteRevolvedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddRevolvedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddRevolvedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
        ("AddLoftedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddLoftedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
        ("AddSweptProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddSweptProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
        ("AddFiniteBaseHelix", NotApplicable(OTHER_FEATURE)),
        ("AddFiniteBaseHelixWithThinWall", NotApplicable(OTHER_FEATURE)),
        ("AddWebNetwork", NotApplicable(OTHER_FEATURE)),
        ("AddThickenFeature", NotApplicable(OTHER_FEATURE)),
        ("AddBoxByCenter", NotApplicable(OTHER_FEATURE)),
        ("AddBoxByTwoPoints", NotApplicable(OTHER_FEATURE)),
        ("AddBoxByThreePoints", NotApplicable(OTHER_FEATURE)),
        ("AddCylinderByCenterAndRadius", NotApplicable(OTHER_FEATURE)),
        ("AddSphereByCenterAndRadius", NotApplicable(OTHER_FEATURE)),
        ("AddFiniteRevolvedProtrusionSync", NotApplicable(SYNCHRONOUS)),
        ("AddRevolvedProtrusionSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteBaseHelixSync", NotApplicable(SYNCHRONOUS)),
        ("AddFiniteBaseHelixSyncWithThinWall", NotApplicable(SYNCHRONOUS)),
        ("AddBaseTab", NotApplicable(SHEET_METAL)),
        ("AddBaseTabWithMultipleProfiles", NotApplicable(SHEET_METAL)),
        ("AddBaseContourFlange", NotApplicable(SHEET_METAL)),
        ("AddBaseContourFlangeByBendDeductionOrBendAllowance", NotApplicable(SHEET_METAL)),
        ("AddLoftedFlange", NotApplicable(SHEET_METAL)),
        ("AddLoftedFlangeEx", NotApplicable(SHEET_METAL)),
        ("AddLoftedFlangeByBendDeductionOrBendAllowance", NotApplicable(SHEET_METAL)),
        ("SaveAsFlatDXF", NotApplicable(SHEET_METAL)),
        ("SaveAsFlatDXFEx", NotApplicable(SHEET_METAL)),
        ("SaveAsFlatDXF_BIDM", NotApplicable(SHEET_METAL)),
        ("AddBodyFeature", NotApplicable(BODY_WORK)),
        ("AddByConstruction", NotApplicable(BODY_WORK)),
        ("AddCopiedPart", NotApplicable(BODY_WORK)),
        ("AddCopiedPartEx", NotApplicable(BODY_WORK)),
        ("AddCopiedPartWithMatchedCoordinateSystems", NotApplicable(BODY_WORK)),
        ("AddBody", NotApplicable(BODY_WORK)),
        ("AddBodyByMeshFacets", NotApplicable(BODY_WORK)),
        ("AddBodyByTag", NotApplicable(BODY_WORK)),
        ("AddSimplifyEnclosure", NotApplicable(BODY_WORK)),
        ("AddLocalSimplifyEnclosure", NotApplicable(BODY_WORK)),
        ("AddSimplifyDuplicate", NotApplicable(BODY_WORK)),
        ("AddAutoSimplify", NotApplicable(BODY_WORK)),
        ("ToggleToDesigns", NotApplicable(BODY_WORK)),
        ("ConvertToMeshes", NotApplicable(BODY_WORK)),
        ("DoRemesh", NotApplicable(BODY_WORK)),
        ("AlignBodyByPrincipalAxis", NotApplicable(BODY_WORK)),
        ("AlignBodyByBestFit", NotApplicable(BODY_WORK)),
        ("AlignBodyByCustomFit", NotApplicable(BODY_WORK)),
        ("SaveAsMirrorPart", NotApplicable(BODY_WORK)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// `Model.ExtrudedProtrusions`: the extruded protrusions of a model.
const EXTRUDED_PROTRUSIONS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ExtrudedProtrusions",
    members: &[
        ("AddFinite", Offered("distance")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One extruded protrusion.
const EXTRUDED_PROTRUSION: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ExtrudedProtrusion",
    members: &[
        ("Name", Used),
        ("Type", Used),
        ("Status", Used),
        ("Suppress", Used),
        ("ModelingModeType", Used),
        ("Depth", NotApplicable(DEPTH_GIVEN)),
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

/// The manifest of `se_extrude`.
pub(super) const SE_EXTRUDE: ToolManifest = ToolManifest {
    tool: "se_extrude",
    types: &[MODELS, EXTRUDED_PROTRUSIONS, EXTRUDED_PROTRUSION],
};

#[cfg(test)]
mod tests;
