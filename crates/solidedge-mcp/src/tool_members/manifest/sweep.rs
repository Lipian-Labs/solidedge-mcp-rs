// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_sweep`, from `backend/com/modeling/sweep.rs` (the path, the add and the
//! look at the new feature), the steps of `backend/com/modeling/feature.rs` it shares with
//! `se_extrude` and `se_revolve` (opening the part, the re-read), its `volume` module (the body
//! re-read) and `backend/com/features.rs` (the feature list re-read), and the arguments of
//! `live/sweep.rs` (`SweepArgs`).
//!
//! The first feature of a part goes through `Models.AddSweptProtrusion`, a later one through
//! `SweptProtrusions.Add`; both take one path and one section. `Models.Count` decides which,
//! and `Models.Item` gives the model. The add takes the profile the tool draws from `path` and
//! the profile of `section`; a member has one mark, so both adds are offered by `path`, the
//! argument that makes a sweep what it is, as `distance` does for `se_extrude`.
//!
//! The tool looks at the new feature itself: it reads `Status` and calls `Delete` on a sweep
//! that made no body. The feature is then read through the ordered feature list, whose last
//! entry it is, so the five members the list's reader reads are used on `SweptProtrusion` too.
//!
//! `Models` is written out here and not taken from `models.rs`: the rows that file shares
//! mark the swept first feature as another kind of feature, which it is for `se_extrude` and
//! `se_revolve` and is not here.
//!
//! Not applicable: on `Models`, the other kinds of first feature, sheet metal, and the work on
//! whole bodies; on the made feature, what any feature offers (topology, display, the feature
//! tree, editing, which covers reading and replacing its path and sections).
//!
//! Left unlisted, so they count as missing: the adds with a thin wall
//! (`Models.AddSweptProtrusionWithThinWall`, `SweptProtrusions.AddWithThinWall`) and the thin
//! wall options of the made feature, and its lock axis, section alignment, face merge, face
//! continuity and the keeping of the section's geometry. Several paths, several sections, the
//! section origins and the start and end extents are arguments of the two adds the tool
//! calls, not members, so they do not show in the counts: the tool always sends one path, one
//! section and no extent.
//!
//! Types left out though the code touches them. As for the other feature tools: the part
//! document, `Model` (the feature collection, the body and its volume), `Body`, `Shells`,
//! `EdgebarFeatures`, and the window and view the tool frames. And the types of the path,
//! which the tool draws with the members `se_sketch` draws a sketch with (`ProfileSets`,
//! `ProfileSet`, `Profiles`, `Profile`, `Lines2d`, `Arcs2d`, `Relations2d`, the reference
//! planes): they are the sketch's types, and `se_hole` leaves them out for its own profile
//! too.

use super::Mark::{NotApplicable, Offered, Used};
use super::models::{PART, SHEET_METAL};
use super::reasons::{
    DISPLAY, EDITING, FEATURE_QUERY, SUPPRESSION, SYNCHRONOUS, TOPOLOGY, TREE_EDIT,
};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The reason given for the first features that are not a swept section.
const OTHER_FEATURE: &str = "another kind of first feature; not a swept section";
/// The reason given for the members that copy, import, simplify, mesh or align bodies.
const BODY_WORK: &str = "works on whole bodies, files or simplified models; it sweeps nothing";

/// `PartDocument.Models`: the models of a part, and the first feature of each.
const MODELS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Models",
    members: &[
        ("Count", Used),
        ("Item", Used),
        ("AddSweptProtrusion", Offered("path")),
        ("AddFiniteExtrudedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddExtrudedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddExtrudedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
        ("AddFiniteRevolvedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddRevolvedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddRevolvedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
        ("AddLoftedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddLoftedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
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

/// `Model.SweptProtrusions`: the swept protrusions of a model.
const SWEPT_PROTRUSIONS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "SweptProtrusions",
    members: &[
        ("Add", Offered("path")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One swept protrusion.
const SWEPT_PROTRUSION: TypeManifest = TypeManifest {
    library: PART,
    type_name: "SweptProtrusion",
    members: &[
        ("Name", Used),
        ("Type", Used),
        ("Status", Used),
        ("Suppress", Used),
        ("ModelingModeType", Used),
        ("Delete", Used),
        ("GetStatusEx", NotApplicable(FEATURE_QUERY)),
        ("Edges", NotApplicable(TOPOLOGY)),
        ("Faces", NotApplicable(TOPOLOGY)),
        ("FacesByRay", NotApplicable(TOPOLOGY)),
        ("Range", NotApplicable(TOPOLOGY)),
        ("SuppressVariable", NotApplicable(SUPPRESSION)),
        ("ShowDimensions", NotApplicable(DISPLAY)),
        ("Visible", NotApplicable(DISPLAY)),
        ("SetStyle", NotApplicable(DISPLAY)),
        ("GetStyle", NotApplicable(DISPLAY)),
        ("Reorder", NotApplicable(TREE_EDIT)),
        ("RollToFeature", NotApplicable(TREE_EDIT)),
        ("Profile", NotApplicable(EDITING)),
        ("GetTraceCurves", NotApplicable(EDITING)),
        ("SetTraceCurves", NotApplicable(EDITING)),
        ("GetCrossSections", NotApplicable(EDITING)),
        ("SetCrossSections", NotApplicable(EDITING)),
        ("GetDimensions", NotApplicable(EDITING)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_sweep`.
pub(super) const SE_SWEEP: ToolManifest = ToolManifest {
    tool: "se_sweep",
    types: &[MODELS, SWEPT_PROTRUSIONS, SWEPT_PROTRUSION],
};

#[cfg(test)]
mod tests;
