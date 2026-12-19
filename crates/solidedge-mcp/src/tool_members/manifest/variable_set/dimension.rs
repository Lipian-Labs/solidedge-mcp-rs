// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Dimension` for `se_variable_set`: a named dimension is an entry of the variable table, and
//! the tool reads and changes it as it does a variable.
//!
//! A dimension is first a thing drawn in a sketch or a drawing, so most of its members have
//! nothing to do with its value. They are marked not applicable in four groups: how it is
//! drawn, what it measures, PMI and drawing views, and what any 2D element has. `Value` and
//! `Formula` are offered and `UnitsType`, `DisplayName` and `Name` used, as the tool's module
//! says; `Expose`, `ExposeName` and `SetComment` are offered and `GetComment` used, as on a
//! variable.
//!
//! Left unlisted, so they count as missing: renaming (`VariableTableName`), limits, ranges
//! and discrete values, the read only flag, the other ways to read and set a
//! value (`AutoScaleSketch` and `SetValueAndUpdateCache` among them), whether the dimension
//! drives (`Constraint`) and its status, the tolerances and fit classes with the display type
//! that shows them, the second value of a chamfer dimension, and `True3DSketchDimension`.

use crate::tool_members::manifest::Mark::{NotApplicable, Offered, Used};
use crate::tool_members::manifest::reasons::ENTRY_KIND;
use crate::tool_members::manifest::{BOOKKEEPING, TypeManifest};

/// The library `Dimension` is in.
pub(super) const FRAMEWORK_SUPPORT: &str = "SolidEdgeFrameworkSupport";

/// The reason given for the text, leader, lines, breaks and jogs of a dimension.
const DRAWN: &str = "how the dimension is drawn; the tool sets its value";
/// The reason given for what a dimension measures, and between what.
const MEASURES: &str = "what the dimension measures; se_sketch places dimensions";
/// The reason given for the members of a PMI dimension and of one in a drawing view.
const PMI_OR_DRAWING: &str = "PMI and drawing views; the tool works on a model's variable table";
/// The reason given for the members a dimension has as any 2D element does.
const ELEMENT_2D: &str = "a generic 2D element member; the tool changes a value";

/// One dimension, as an entry of the variable table.
pub(super) const DIMENSION: TypeManifest = TypeManifest {
    library: FRAMEWORK_SUPPORT,
    type_name: "Dimension",
    members: &[
        ("Formula", Offered("formula")),
        ("Value", Offered("value")),
        ("UnitsType", Used),
        ("Expose", Offered("expose")),
        ("ExposeName", Offered("expose_name")),
        ("SetComment", Offered("comment")),
        ("GetComment", Used),
        ("DisplayName", Used),
        ("Name", Used),
        ("Type", NotApplicable(ENTRY_KIND)),
        ("Style", NotApplicable(DRAWN)),
        ("Leader", NotApplicable(DRAWN)),
        ("Jogged", NotApplicable(DRAWN)),
        ("TerminatorPosition", NotApplicable(DRAWN)),
        ("OffsetLeader", NotApplicable(DRAWN)),
        ("BreakPosition", NotApplicable(DRAWN)),
        ("BreakDistance", NotApplicable(DRAWN)),
        ("ProjectionLineDirection", NotApplicable(DRAWN)),
        ("ProjectionArc", NotApplicable(DRAWN)),
        ("OriginLineDirection", NotApplicable(DRAWN)),
        ("MeasureLineDirection", NotApplicable(DRAWN)),
        ("TrackDistance", NotApplicable(DRAWN)),
        ("LeaderDistance", NotApplicable(DRAWN)),
        ("PrefixString", NotApplicable(DRAWN)),
        ("SuffixString", NotApplicable(DRAWN)),
        ("SubfixString", NotApplicable(DRAWN)),
        ("SuperfixString", NotApplicable(DRAWN)),
        ("OverrideString", NotApplicable(DRAWN)),
        ("TrackAngle", NotApplicable(DRAWN)),
        ("TextScale", NotApplicable(DRAWN)),
        ("DisplayHalf", NotApplicable(DRAWN)),
        ("DisplayByName", NotApplicable(DRAWN)),
        ("Inspection", NotApplicable(DRAWN)),
        ("SetJogPoint1Distance", NotApplicable(DRAWN)),
        ("GetJogPoint1Distance", NotApplicable(DRAWN)),
        ("SetJogPoint2", NotApplicable(DRAWN)),
        ("GetJogPoint2", NotApplicable(DRAWN)),
        ("SetJogPoint3Distance", NotApplicable(DRAWN)),
        ("GetJogPoint3Distance", NotApplicable(DRAWN)),
        ("SetTextOffsets", NotApplicable(DRAWN)),
        ("GetTextOffsets", NotApplicable(DRAWN)),
        ("PrefixInside", NotApplicable(DRAWN)),
        ("OverrideChamferAngleString", NotApplicable(DRAWN)),
        ("ProjectionLineAngle1", NotApplicable(DRAWN)),
        ("ProjectionLineAngle2", NotApplicable(DRAWN)),
        ("GetDisplayData", NotApplicable(DRAWN)),
        ("SubfixString2", NotApplicable(DRAWN)),
        ("SubfixAlignment", NotApplicable(DRAWN)),
        ("AddProjectionLineBreaks", NotApplicable(DRAWN)),
        ("ClearProjectionLineBreaks", NotApplicable(DRAWN)),
        ("GetBreakingDimensionsCount", NotApplicable(DRAWN)),
        ("AbsoluteTrackDistance", NotApplicable(DRAWN)),
        ("PrefixDisplayedText", NotApplicable(DRAWN)),
        ("SuperfixDisplayedText", NotApplicable(DRAWN)),
        ("SuffixDisplayedText", NotApplicable(DRAWN)),
        ("SubfixDisplayedText", NotApplicable(DRAWN)),
        ("Subfix2DisplayedText", NotApplicable(DRAWN)),
        ("RadialExtensionDistance", NotApplicable(DRAWN)),
        ("GetMultipleJogPoints", NotApplicable(DRAWN)),
        ("SetMultipleJogPoints", NotApplicable(DRAWN)),
        ("RemoveFromAlignmentSet", NotApplicable(DRAWN)),
        ("BreakAlignmentSet", NotApplicable(DRAWN)),
        ("EnablePrefix", NotApplicable(DRAWN)),
        ("SetOrientation", NotApplicable(DRAWN)),
        ("SetQuadrant", NotApplicable(DRAWN)),
        ("DimensionType", NotApplicable(MEASURES)),
        ("MeasurementAxis", NotApplicable(MEASURES)),
        ("MeasurementAxisDirection", NotApplicable(MEASURES)),
        ("MeasurementAxisEx", NotApplicable(MEASURES)),
        ("AngleClockwise", NotApplicable(MEASURES)),
        ("AngleCompliment", NotApplicable(MEASURES)),
        ("Axis", NotApplicable(MEASURES)),
        ("Plane", NotApplicable(MEASURES)),
        ("GetRelatedCount", NotApplicable(MEASURES)),
        ("GetRelated", NotApplicable(MEASURES)),
        ("GroupMemberType", NotApplicable(MEASURES)),
        ("ChamferDimensionMode", NotApplicable(MEASURES)),
        ("PMIPlane", NotApplicable(PMI_OR_DRAWING)),
        ("PMITrackDistance", NotApplicable(PMI_OR_DRAWING)),
        ("SetPMIEditDirection", NotApplicable(PMI_OR_DRAWING)),
        ("HidePMI", NotApplicable(PMI_OR_DRAWING)),
        ("ReattachToDrawingView", NotApplicable(PMI_OR_DRAWING)),
        ("Index", NotApplicable(ELEMENT_2D)),
        ("Key", NotApplicable(ELEMENT_2D)),
        ("Document", NotApplicable(ELEMENT_2D)),
        ("ZOrder", NotApplicable(ELEMENT_2D)),
        ("Layer", NotApplicable(ELEMENT_2D)),
        ("Copy", NotApplicable(ELEMENT_2D)),
        ("Cut", NotApplicable(ELEMENT_2D)),
        ("Delete", NotApplicable(ELEMENT_2D)),
        ("Move", NotApplicable(ELEMENT_2D)),
        ("Scale", NotApplicable(ELEMENT_2D)),
        ("Rotate", NotApplicable(ELEMENT_2D)),
        ("Range", NotApplicable(ELEMENT_2D)),
        ("Duplicate", NotApplicable(ELEMENT_2D)),
        ("Mirror", NotApplicable(ELEMENT_2D)),
        ("BringToFront", NotApplicable(ELEMENT_2D)),
        ("BringForward", NotApplicable(ELEMENT_2D)),
        ("SendToBack", NotApplicable(ELEMENT_2D)),
        ("SendBackward", NotApplicable(ELEMENT_2D)),
        ("Select", NotApplicable(ELEMENT_2D)),
        ("KeyPointCount", NotApplicable(ELEMENT_2D)),
        ("GetKeyPoint", NotApplicable(ELEMENT_2D)),
        ("SetKeyPoint", NotApplicable(ELEMENT_2D)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
    ],
};
