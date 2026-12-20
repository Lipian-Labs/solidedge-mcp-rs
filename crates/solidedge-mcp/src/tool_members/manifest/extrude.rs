// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_extrude`, from `backend/com/modeling/feature.rs` (the add), its `extent`
//! module (the through-all, through-next and from/to adds and their check), its `from_to`
//! module (the planes of a from/to add), its `volume` module (the body re-read) and
//! `backend/com/features.rs` (the feature list re-read), and the arguments of
//! `live/modeling.rs` (`ExtrudeArgs`).
//!
//! The first feature of a part goes through `Models.AddFiniteExtrudedProtrusion`, a later one
//! through `ExtrudedProtrusions.AddFinite`; both take `distance` and the plane side of `side`.
//! `Models.Count` decides which, and `Models.Item` gives the model. A later feature can also go
//! through `ExtrudedProtrusions.AddThroughNext`, `ExtrudedProtrusions.AddThroughAll` or
//! `ExtrudedProtrusions.AddFromTo`, chosen by `through_next`, `through_all` and `from_plane`
//! with `to_plane`. The made feature is not kept: the tool reads the last entry of the ordered
//! feature list, which is that feature, so the five members the list's reader reads are used
//! on `ExtrudedProtrusion`. After a through-next, through-all or from/to add the tool also
//! reads `Status` and `ExtentType` from the feature the add answered, and calls `Delete` on
//! one that failed.
//!
//! The rows of `Models` every tool with a first feature shares are in `models.rs`; the ones
//! here are this tool's own.
//!
//! Not applicable: on `Models`, the other kinds of first feature, sheet metal, and the work on
//! whole bodies; on the made feature, what any feature offers (topology, display, the feature
//! tree, editing) and `Depth`, which `distance` gives to the add call.
//!
//! Left unlisted, so they count as missing: the other extents (to a key point, a second
//! direction), offsets from a face, draft and crown treatments, thin walls, several profiles at
//! once, the profile side (the tool always sends the same one) and the extent side of the made
//! feature.
//!
//! Types left out though the code touches them, since every feature tool shares them and
//! `se_hole` leaves them out too: the part document (`Models`, `DesignEdgebarFeatures`),
//! `Model` (the feature collection, the body and its volume), `Body`, `Shells`,
//! `EdgebarFeatures`, the window and view the tool frames, and the sketch's `Profile`, whose
//! `Visible` is put to false. Also `RefPlanes` and `RefPlane` (a base plane of a from/to
//! extent, fetched as `se_sketch` fetches its plane, which leaves them out too).

use super::Mark::{NotApplicable, Offered, Used};
use super::models::first_feature_models;
use super::reasons::{DEPTH_GIVEN, DISPLAY, EDITING, SUPPRESSION, TOPOLOGY, TREE_EDIT};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_extrude` is in.
const PART: &str = "SolidEdgePart";

/// The reason given for the first features that are not an extruded sketch.
const OTHER_FEATURE: &str = "another kind of first feature; not an extruded sketch";
/// The reason given for the members that copy, import, simplify, mesh or align bodies.
const BODY_WORK: &str = "works on whole bodies, files or simplified models; it extrudes nothing";

/// `PartDocument.Models`: the models of a part, and the first feature of each.
const MODELS: TypeManifest = first_feature_models!(
    other: OTHER_FEATURE,
    bodies: BODY_WORK,
    own: [
        ("Count", Used),
        ("Item", Used),
        ("AddFiniteExtrudedProtrusion", Offered("distance")),
        ("AddFiniteRevolvedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddRevolvedProtrusion", NotApplicable(OTHER_FEATURE)),
        ("AddRevolvedProtrusionWithThinWall", NotApplicable(OTHER_FEATURE)),
    ]
);

/// `Model.ExtrudedProtrusions`: the extruded protrusions of a model.
const EXTRUDED_PROTRUSIONS: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ExtrudedProtrusions",
    members: &[
        ("AddFinite", Offered("distance")),
        ("AddThroughNext", Offered("through_next")),
        ("AddThroughAll", Offered("through_all")),
        ("AddFromTo", Offered("from_plane")),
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
        ("ExtentType", Used),
        ("Delete", Used),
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
