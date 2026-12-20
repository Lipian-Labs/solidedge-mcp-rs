// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Profile` in the manifest of `se_sketch`.

use super::reasons::{OBJECT_TYPE, PART, SHOWN};
use crate::tool_members::manifest::Mark::{NotApplicable, Offered, Used};
use crate::tool_members::manifest::{BOOKKEEPING, TypeManifest};

/// The reason given for the plane of a profile.
const PLANE_GIVEN: &str = "the plane of the profile; `plane` gives it to `Profiles.Add`";
/// The reason given for deleting one profile.
const SET_DELETED: &str = "deletes one profile; the tool deletes the whole profile set";
/// The reason given for the clipboard.
const CLIPBOARD: &str = "pastes the clipboard; the tool draws from its arguments";
/// The reason given for the centres another feature tool places.
const OTHER_CENTRES: &str = "centres of a hole or a mounting boss; the feature's own tool has them";
/// The reason given for the annotations and pictures a profile can hold.
const ANNOTATION: &str = "an annotation or a picture; it is not profile geometry";
/// The reason given for the other members that convert between the plane and the model.
const COORDINATES: &str =
    "converts between plane and model coordinates; the tool takes plane coordinates";
/// The reason given for what can be asked of a drawn profile.
const QUERY: &str = "a query on the drawn profile; not an option of drawing it";

/// One profile: the sketch itself. The tool takes the three element collections it draws in,
/// its relations and its dimensions, projects the two other base planes for the base axes (on
/// an angled plane it makes two drawn lines construction elements instead), makes the line of
/// `axis` the axis of revolution, and ends it. On a made plane it converts three sketch points
/// to part coordinates to give the sketch's frame.
pub(super) const PROFILE: TypeManifest = TypeManifest {
    library: PART,
    type_name: "Profile",
    members: &[
        ("Lines2d", Used),
        ("Arcs2d", Used),
        ("Circles2d", Used),
        ("Relations2d", Used),
        ("Dimensions", Used),
        ("ProjectRefPlane", Used),
        ("ToggleConstruction", Used),
        ("End", Used),
        ("SetAxisOfRevolution", Offered("axis")),
        ("Plane", NotApplicable(PLANE_GIVEN)),
        ("Delete", NotApplicable(SET_DELETED)),
        ("Paste", NotApplicable(CLIPBOARD)),
        ("Holes2d", NotApplicable(OTHER_CENTRES)),
        ("MountingBoss2dCollection", NotApplicable(OTHER_CENTRES)),
        ("DrawingObjects", NotApplicable(ANNOTATION)),
        ("FeatureControlFrames", NotApplicable(ANNOTATION)),
        ("Balloons", NotApplicable(ANNOTATION)),
        ("CornerAnnotations", NotApplicable(ANNOTATION)),
        ("DatumFrames", NotApplicable(ANNOTATION)),
        ("DatumPoints", NotApplicable(ANNOTATION)),
        ("DatumTargets", NotApplicable(ANNOTATION)),
        ("Leaders", NotApplicable(ANNOTATION)),
        ("SurfaceFinishSymbols", NotApplicable(ANNOTATION)),
        ("WeldSymbols", NotApplicable(ANNOTATION)),
        ("GostWeldSymbols", NotApplicable(ANNOTATION)),
        ("TextBoxes", NotApplicable(ANNOTATION)),
        ("Images2d", NotApplicable(ANNOTATION)),
        ("ComponentImages2d", NotApplicable(ANNOTATION)),
        ("Convert3DCoordinate", NotApplicable(COORDINATES)),
        ("Convert2DCoordinate", Used),
        ("GetMatrix", NotApplicable(COORDINATES)),
        ("OrderedGeometry", NotApplicable(QUERY)),
        ("CurveBody", NotApplicable(QUERY)),
        ("GetRegionBody", NotApplicable(QUERY)),
        ("AreaPropertiesCollection", NotApplicable(QUERY)),
        ("MapGeometryToCurves", NotApplicable(QUERY)),
        ("MapPoint2dToCurveVertex", NotApplicable(QUERY)),
        ("GetElementSegmentID", NotApplicable(QUERY)),
        ("Visible", NotApplicable(SHOWN)),
        ("GetElementHasAutomaticLinearStyle", NotApplicable(SHOWN)),
        ("SetElementToAutomaticLinearStyle", NotApplicable(SHOWN)),
        ("Type", NotApplicable(OBJECT_TYPE)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
        ("DisplayName", NotApplicable(BOOKKEEPING)),
        ("EdgebarName", NotApplicable(BOOKKEEPING)),
        ("SystemName", NotApplicable(BOOKKEEPING)),
    ],
};
