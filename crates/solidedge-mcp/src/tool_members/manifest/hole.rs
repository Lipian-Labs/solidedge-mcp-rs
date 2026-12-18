// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_hole`, from `backend/com/modeling/hole.rs` and its `data`, `options`,
//! `thread` and `locate` modules (the members named in their `what` labels and calls) and the
//! arguments of `live/holes.rs` (`HoleArgs`).
//!
//! `HoleDataCollection.Add` takes several arguments at once (kind, diameter, counterbore and
//! countersink sizes), so it is used; each of those sizes is offered through the hole data member
//! that holds it and is read back. `Holes.AddFinite` and `Holes.AddThroughAll` are chosen by
//! `depth` and `through_all`, and `Holes2d.Add` takes the centres of `at`. The centre (`Hole2d`)
//! is only passed to a dimension call, so none of its members is used.

use super::Mark::{NotApplicable, Offered, Used};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_hole` is in.
const PART: &str = "SolidEdgePart";

/// `PartDocument.HoleDataCollection`.
const HOLE_DATA_COLLECTION: TypeManifest = TypeManifest {
    library: PART,
    type_name: "HoleDataCollection",
    members: &[
        ("Add", Used),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One hole's data: its kind, sizes and thread.
const HOLE_DATA: TypeManifest = TypeManifest {
    library: PART,
    type_name: "HoleData",
    members: &[
        ("HoleType", Used),
        ("HoleDiameter", Offered("diameter")),
        ("CounterboreDiameter", Offered("counterbore_diameter")),
        ("CounterboreDepth", Offered("counterbore_depth")),
        ("CountersinkDiameter", Offered("countersink_diameter")),
        ("CountersinkAngle", Offered("countersink_angle")),
        ("BottomAngle", Offered("bottom_angle")),
        ("VBottomDimType", Offered("depth_to")),
        ("HeadClearance", Offered("kind")),
        ("SetStartChamfer", Offered("start_chamfer")),
        ("SetEndChamfer", Offered("end_chamfer")),
        ("SetNeckChamfer", Offered("neck_chamfer")),
        ("Standard", Offered("standard")),
        ("Fit", Used),
        ("SubType", Used),
        ("TreatmentType", Used),
        ("ThreadDataByDescription", Offered("size")),
        ("ThreadDiameterOption", Offered("cut_diameter")),
        ("SetPhysicalThreadClearance", Offered("thread_clearance")),
        ("ThreadDepthMethod", Used),
        ("ThreadDepth", Offered("thread_depth")),
        ("IsThreadLeftHanded", Offered("left_handed")),
        ("ThreadDescription", Used),
        ("ThreadNominalDiameter", Used),
        ("ThreadTapDrillDiameter", Used),
        ("ThreadMinorDiameter", Used),
        ("Delete", Used),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};

/// `Model.Holes`: the hole features of a model.
const HOLES: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Holes",
    members: &[
        ("AddFinite", Offered("depth")),
        ("AddThroughAll", Offered("through_all")),
        ("AddFiniteEx", Offered("physical_thread")),
        ("AddThroughAllEx", Offered("physical_thread")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One hole feature.
const HOLE: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Hole",
    members: &[
        ("Status", Used),
        ("Name", Used),
        ("Depth", Used),
        ("CreatePhysicalThread", Used),
        ("Delete", Used),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};

/// `Profile.Holes2d`: the hole centres of a profile.
const HOLES_2D: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Holes2d",
    members: &[
        ("Add", Offered("at")),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("Count", NotApplicable(COLLECTION)),
        ("Item", NotApplicable(COLLECTION)),
        ("_NewEnum", NotApplicable(COLLECTION)),
    ],
};

/// One hole centre in a profile.
const HOLE_2D: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Hole2d",
    members: &[
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
    ],
};

/// The manifest of `se_hole`.
pub(super) const SE_HOLE: ToolManifest = ToolManifest {
    tool: "se_hole",
    types: &[HOLE_DATA_COLLECTION, HOLE_DATA, HOLES, HOLE, HOLES_2D, HOLE_2D],
};

#[cfg(test)]
mod tests;
