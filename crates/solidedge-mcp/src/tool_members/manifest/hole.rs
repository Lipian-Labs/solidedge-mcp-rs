// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_hole`, from `backend/com/modeling/hole.rs` and its `data`, `options`,
//! `tolerance`, `thread`, `pipe`, `taper` and `locate` modules (the members named in their
//! `what` labels and calls) and the arguments of `live/holes.rs` (`HoleArgs`).
//!
//! `HoleDataCollection.Add` takes several arguments at once (kind, diameter, counterbore and
//! countersink sizes), so it is used; each of those sizes is offered through the hole data member
//! that holds it and is read back. `Holes.AddFinite`, `Holes.AddThroughAll`,
//! `Holes.AddThroughNext` and `Holes.AddFromTo` are chosen by `depth`, `through_all`,
//! `through_next` and `from_plane` with `to_plane`, and `Holes2d.Add` takes the centres of
//! `at`. The centre (`Hole2d`) is only passed to a dimension call, so none of its members is
//! used. `physical_thread` chooses the `Ex` form of each add, `Holes.AddFromToEx` between two
//! planes as the others. The planes of a from/to hole come
//! from `RefPlanes` and `RefPlane`, which are left out here as for the extrusions.
//!
//! Members that are not something a caller sets when placing a hole are marked not applicable,
//! each with a short reason: other ways to add a hole (synchronous, multi-body), and what the
//! made feature and the centre offer as any feature or 2D element does (topology, display,
//! suppression, the feature tree, editing). The real options the tool does not offer yet stay
//! unlisted, so they count as missing.
//!
//! The hole data has a group of eight tolerance members per size. `tolerances` drives the
//! applied, type and two unit tolerance members of six groups, and the class names of the
//! hole's diameter, whose two limits are read back. A depth takes no fit class. The class
//! members of the counterbore and countersink diameters were not measured and the
//! `ThreadTaperDepth` group is not offered, so both stay unlisted.
//!
//! A tapered hole is a regular hole with the treatment 38: `taper` drives `TaperMethod` and
//! `Taper`, and `diameter_at` drives `TaperDimType`. `TaperRValue` and `TaperLValue` give the
//! same taper as a ratio, so they are not applicable.
//!
//! A pipe thread needs no argument of its own: its family comes from the `size`. So
//! `ThreadSetting` is read to tell the family, and the thread detail members of a pipe size
//! (`InternalThreadDescription`, `ThreadExternalDiameter`, the two effective thread lengths,
//! `ThreadHeight`, `ThreadLocation`, `ThreadOffset` and `ThreadTaperAngle`) are read and
//! reported. They are used, not offered: measured, putting any of them changes nothing in
//! the solid.

use super::Mark::{NotApplicable, Offered, Used};
use super::{BOOKKEEPING, COLLECTION, ToolManifest, TypeManifest};

/// The library every type of `se_hole` is in.
const PART: &str = "SolidEdgePart";

/// The reason given for the ways to add a hole in synchronous modeling.
const SYNCHRONOUS: &str = "synchronous modeling; the tool works in ordered mode";
/// The reason given for the members that take or give several bodies.
const MULTI_BODY: &str = "multi-body targets; the tool works on the one design body";
/// The reason given for the topology of a made hole.
const TOPOLOGY: &str = "a topology query on the made feature; not a hole option";
/// The reason given for the suppression of a made hole.
const SUPPRESSION: &str = "se_feature_suppress owns suppression";
/// The reason given for the facts of a made hole the tool does not need.
const FEATURE_QUERY: &str = "a feature query; the tool reads Status";
/// The reason given for how a made hole is shown.
const DISPLAY: &str = "display of the made feature; not a hole option";
/// The reason given for the members that move a made hole in the feature tree.
const TREE_EDIT: &str = "a feature tree edit; not a hole option";
/// The reason given for the members that read or change what a made hole was built from.
const EDITING: &str = "for editing a made hole; the tool places new ones";
/// The reason given for the hole data members that only read what a setter put.
const READ_SIDE: &str = "the read side of a setter";
/// The reason given for the two values of a taper given as R over L.
const TAPER_AS_RATIO: &str = "the same taper as a ratio, which `taper` gives";
/// The reason given for the fit class members of a depth.
const FIT_FOR_DIAMETER: &str = "a fit class is for a diameter";
/// The reason given for the members a centre has as any 2D element does.
const ELEMENT_2D: &str =
    "a generic 2D element member; the tool places the centre once and locates it by dimensions";

/// `PartDocument.HoleDataCollection`.
const HOLE_DATA_COLLECTION: TypeManifest = TypeManifest {
    library: PART,
    type_name: "HoleDataCollection",
    members: &[
        ("Add", Used),
        ("AddEx", NotApplicable("the data of Add plus puts the tool already makes one by one")),
        ("Copy", NotApplicable("copies hole data between documents; the tool makes its own")),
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
        ("TaperMethod", Offered("taper")),
        ("Taper", Offered("taper")),
        ("TaperDimType", Offered("diameter_at")),
        ("TaperLValue", NotApplicable(TAPER_AS_RATIO)),
        ("TaperRValue", NotApplicable(TAPER_AS_RATIO)),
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
        ("ThreadSetting", Used),
        ("InternalThreadDescription", Used),
        ("ThreadExternalDiameter", Used),
        ("OutsideEffectiveThreadLength", Used),
        ("InsideEffectiveThreadLength", Used),
        ("ThreadHeight", Used),
        ("ThreadLocation", Used),
        ("ThreadOffset", Used),
        ("ThreadTaperAngle", Used),
        ("IsHoleDiameterToleranceApplied", Offered("tolerances")),
        ("HoleDiameterToleranceType", Offered("tolerances")),
        ("HoleDiameterUnitToleranceUpper", Offered("tolerances")),
        ("HoleDiameterUnitToleranceLower", Offered("tolerances")),
        ("IsHoleDepthToleranceApplied", Offered("tolerances")),
        ("HoleDepthToleranceType", Offered("tolerances")),
        ("HoleDepthUnitToleranceUpper", Offered("tolerances")),
        ("HoleDepthUnitToleranceLower", Offered("tolerances")),
        ("IsCounterBoreDiameterToleranceApplied", Offered("tolerances")),
        ("CounterBoreDiameterToleranceType", Offered("tolerances")),
        ("CounterBoreDiameterUnitToleranceUpper", Offered("tolerances")),
        ("CounterBoreDiameterUnitToleranceLower", Offered("tolerances")),
        ("IsCounterBoreDepthToleranceApplied", Offered("tolerances")),
        ("CounterBoreDepthToleranceType", Offered("tolerances")),
        ("CounterBoreDepthUnitToleranceUpper", Offered("tolerances")),
        ("CounterBoreDepthUnitToleranceLower", Offered("tolerances")),
        ("IsCounterSinkDiameterToleranceApplied", Offered("tolerances")),
        ("CounterSinkDiameterToleranceType", Offered("tolerances")),
        ("CounterSinkDiameterUnitToleranceUpper", Offered("tolerances")),
        ("CounterSinkDiameterUnitToleranceLower", Offered("tolerances")),
        ("IsHeadClearanceToleranceApplied", Offered("tolerances")),
        ("HeadClearanceToleranceType", Offered("tolerances")),
        ("HeadClearanceUnitToleranceUpper", Offered("tolerances")),
        ("HeadClearanceUnitToleranceLower", Offered("tolerances")),
        ("HoleDiameterToleranceHoleClassName", Offered("tolerances")),
        ("HoleDiameterToleranceShaftClassName", Offered("tolerances")),
        ("HoleDiameterToleranceHoleClassUpper", Used),
        ("HoleDiameterToleranceHoleClassLower", Used),
        ("HoleDepthToleranceHoleClassName", NotApplicable(FIT_FOR_DIAMETER)),
        ("HoleDepthToleranceHoleClassUpper", NotApplicable(FIT_FOR_DIAMETER)),
        ("HoleDepthToleranceHoleClassLower", NotApplicable(FIT_FOR_DIAMETER)),
        ("HoleDepthToleranceShaftClassName", NotApplicable(FIT_FOR_DIAMETER)),
        ("CounterBoreDepthToleranceHoleClassName", NotApplicable(FIT_FOR_DIAMETER)),
        ("CounterBoreDepthToleranceHoleClassUpper", NotApplicable(FIT_FOR_DIAMETER)),
        ("CounterBoreDepthToleranceHoleClassLower", NotApplicable(FIT_FOR_DIAMETER)),
        ("CounterBoreDepthToleranceShaftClassName", NotApplicable(FIT_FOR_DIAMETER)),
        ("HeadClearanceToleranceHoleClassName", NotApplicable(FIT_FOR_DIAMETER)),
        ("HeadClearanceToleranceHoleClassUpper", NotApplicable(FIT_FOR_DIAMETER)),
        ("HeadClearanceToleranceHoleClassLower", NotApplicable(FIT_FOR_DIAMETER)),
        ("HeadClearanceToleranceShaftClassName", NotApplicable(FIT_FOR_DIAMETER)),
        ("Delete", Used),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
        ("Name", NotApplicable("generated by Solid Edge")),
        ("Size", NotApplicable("read back as ThreadDescription already")),
        ("Units", NotApplicable("measured: it changes nothing in the hole")),
        ("Transfer", NotApplicable("writes to the hole database file")),
        ("GetStartChamfer", NotApplicable(READ_SIDE)),
        ("GetNeckChamfer", NotApplicable(READ_SIDE)),
        ("GetEndChamfer", NotApplicable(READ_SIDE)),
        ("GetPhysicalThreadClearance", NotApplicable(READ_SIDE)),
    ],
};

/// `Model.Holes`: the hole features of a model.
const HOLES: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Holes",
    members: &[
        ("AddFinite", Offered("depth")),
        ("AddThroughAll", Offered("through_all")),
        ("AddThroughNext", Offered("through_next")),
        ("AddFromTo", Offered("from_plane")),
        ("AddFiniteEx", Offered("physical_thread")),
        ("AddThroughAllEx", Offered("physical_thread")),
        ("AddThroughNextEx", Offered("through_next")),
        ("AddFromToEx", Offered("physical_thread")),
        ("AddSync", NotApplicable(SYNCHRONOUS)),
        ("AddSyncEx", NotApplicable(SYNCHRONOUS)),
        ("AddSyncMultiBody", NotApplicable(SYNCHRONOUS)),
        ("AddMultiBody", NotApplicable(MULTI_BODY)),
        (
            "RecognizeAndCreateHoleGroups",
            NotApplicable("recognises holes on imported bodies; it places none"),
        ),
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
        (
            "CreatePhysicalThreadAndReturnStatus",
            NotApplicable("the thread is modelled with the hole; CreatePhysicalThread is read"),
        ),
        ("DraftAngle", NotApplicable("not a hole option: it reads 0")),
        ("Edges", NotApplicable(TOPOLOGY)),
        ("Faces", NotApplicable(TOPOLOGY)),
        ("FacesByRay", NotApplicable(TOPOLOGY)),
        ("TopCap", NotApplicable(TOPOLOGY)),
        ("BottomCap", NotApplicable(TOPOLOGY)),
        ("SideFaces", NotApplicable(TOPOLOGY)),
        ("GetTopologyParents", NotApplicable(TOPOLOGY)),
        ("Range", NotApplicable(TOPOLOGY)),
        ("Suppress", NotApplicable(SUPPRESSION)),
        ("SuppressVariable", NotApplicable(SUPPRESSION)),
        ("Type", NotApplicable(FEATURE_QUERY)),
        ("ModelingModeType", NotApplicable(FEATURE_QUERY)),
        ("HasExternalLink", NotApplicable(FEATURE_QUERY)),
        ("GetStatusEx", NotApplicable(FEATURE_QUERY)),
        ("ShowDimensions", NotApplicable(DISPLAY)),
        ("Visible", NotApplicable(DISPLAY)),
        ("SetStyle", NotApplicable(DISPLAY)),
        ("GetStyle", NotApplicable(DISPLAY)),
        ("Reorder", NotApplicable(TREE_EDIT)),
        ("RollToFeature", NotApplicable(TREE_EDIT)),
        ("GetProfiles", NotApplicable(EDITING)),
        ("SetProfiles", NotApplicable(EDITING)),
        ("Profile", NotApplicable(EDITING)),
        ("GetDimensions", NotApplicable(EDITING)),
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
        ("index", NotApplicable(ELEMENT_2D)),
        ("Name", NotApplicable(ELEMENT_2D)),
        ("Type", NotApplicable(ELEMENT_2D)),
        ("ZOrder", NotApplicable(ELEMENT_2D)),
        ("Key", NotApplicable(ELEMENT_2D)),
        ("Document", NotApplicable(ELEMENT_2D)),
        ("KeyPointCount", NotApplicable(ELEMENT_2D)),
        ("GetCenterPoint", NotApplicable(ELEMENT_2D)),
        ("SetCenterPoint", NotApplicable(ELEMENT_2D)),
        ("GetKeyPoint", NotApplicable(ELEMENT_2D)),
        ("SetKeyPoint", NotApplicable(ELEMENT_2D)),
        ("Delete", NotApplicable(ELEMENT_2D)),
        ("Move", NotApplicable(ELEMENT_2D)),
        ("Scale", NotApplicable(ELEMENT_2D)),
        ("Rotate", NotApplicable(ELEMENT_2D)),
        ("Mirror", NotApplicable(ELEMENT_2D)),
        ("Duplicate", NotApplicable(ELEMENT_2D)),
        ("Select", NotApplicable(ELEMENT_2D)),
        ("Range", NotApplicable(ELEMENT_2D)),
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
