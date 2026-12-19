// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `Models` table of the tools whose first feature goes through `Models` (`se_extrude`,
//! `se_revolve`): the rows that are the same whatever the tool is, written once.
//!
//! A table is one array, and constant arrays cannot be joined, so the shared rows are a macro
//! and not a constant: `first_feature_models!` puts the tool's own rows first, then the shared
//! ones. A tool gives its own rows (its first-feature call, and the first features of its kind
//! it rules out) and its wording of the two reasons that name what the tool does. A member no
//! row names stays unlisted, so it counts as missing.

/// The library `Models` is in.
pub(super) const PART: &str = "SolidEdgePart";

/// The reason given for the first features and exports of sheet metal.
pub(super) const SHEET_METAL: &str = "sheet metal; the tool works on a part";

/// The `Models` table of one tool: its `own` rows, then the rows every such tool shares. `other`
/// is the tool's reason for the first features of another kind, `bodies` its reason for the
/// members that work on whole bodies.
macro_rules! first_feature_models {
    (@table [$($own:expr),*] $($reason:expr => [$($name:literal),* $(,)?])*) => {
        $crate::tool_members::manifest::TypeManifest {
            library: $crate::tool_members::manifest::models::PART,
            type_name: "Models",
            members: &[
                $($own,)*
                $($(($name, $crate::tool_members::manifest::Mark::NotApplicable($reason)),)*)*
            ],
        }
    };
    (other: $other:expr, bodies: $bodies:expr, own: [$($own:expr),* $(,)?]) => {
        $crate::tool_members::manifest::models::first_feature_models!(
            @table [$($own),*]
            $other => [
                "AddLoftedProtrusion",
                "AddLoftedProtrusionWithThinWall",
                "AddSweptProtrusion",
                "AddSweptProtrusionWithThinWall",
                "AddFiniteBaseHelix",
                "AddFiniteBaseHelixWithThinWall",
                "AddWebNetwork",
                "AddThickenFeature",
                "AddBoxByCenter",
                "AddBoxByTwoPoints",
                "AddBoxByThreePoints",
                "AddCylinderByCenterAndRadius",
                "AddSphereByCenterAndRadius",
            ]
            $crate::tool_members::manifest::reasons::SYNCHRONOUS => [
                "AddFiniteRevolvedProtrusionSync",
                "AddRevolvedProtrusionSync",
                "AddFiniteBaseHelixSync",
                "AddFiniteBaseHelixSyncWithThinWall",
            ]
            $crate::tool_members::manifest::models::SHEET_METAL => [
                "AddBaseTab",
                "AddBaseTabWithMultipleProfiles",
                "AddBaseContourFlange",
                "AddBaseContourFlangeByBendDeductionOrBendAllowance",
                "AddLoftedFlange",
                "AddLoftedFlangeEx",
                "AddLoftedFlangeByBendDeductionOrBendAllowance",
                "SaveAsFlatDXF",
                "SaveAsFlatDXFEx",
                "SaveAsFlatDXF_BIDM",
            ]
            $bodies => [
                "AddBodyFeature",
                "AddByConstruction",
                "AddCopiedPart",
                "AddCopiedPartEx",
                "AddCopiedPartWithMatchedCoordinateSystems",
                "AddBody",
                "AddBodyByMeshFacets",
                "AddBodyByTag",
                "AddSimplifyEnclosure",
                "AddLocalSimplifyEnclosure",
                "AddSimplifyDuplicate",
                "AddAutoSimplify",
                "ToggleToDesigns",
                "ConvertToMeshes",
                "DoRemesh",
                "AlignBodyByPrincipalAxis",
                "AlignBodyByBestFit",
                "AlignBodyByCustomFit",
                "SaveAsMirrorPart",
            ]
            $crate::tool_members::manifest::BOOKKEEPING => ["Application", "Parent"]
            $crate::tool_members::manifest::COLLECTION => ["_NewEnum"]
        )
    };
}

pub(super) use first_feature_models;
