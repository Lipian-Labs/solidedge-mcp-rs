// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Line2d` in the manifest of `se_sketch`.

use super::reasons::{ELEMENT, OBJECT_TYPE, SHOWN, SUPPORT};
use crate::tool_members::manifest::Mark::{NotApplicable, Used};
use crate::tool_members::manifest::{BOOKKEEPING, TypeManifest};

/// The reason given for the ends and the length of a line.
const ENDS_GIVEN: &str = "the ends of the line; `elements` gives them to the add call";

/// One line. The tool reads the angle of the two lines `Profile.ProjectRefPlane` answers, to
/// tell the base x axis from the base y axis; the lines it draws are only passed on to the
/// relation and dimension calls.
pub(super) const LINE_2D: TypeManifest = TypeManifest {
    library: SUPPORT,
    type_name: "Line2d",
    members: &[
        ("Angle", Used),
        ("Length", NotApplicable(ENDS_GIVEN)),
        ("GetStartPoint", NotApplicable(ENDS_GIVEN)),
        ("SetStartPoint", NotApplicable(ENDS_GIVEN)),
        ("GetEndPoint", NotApplicable(ENDS_GIVEN)),
        ("SetEndPoint", NotApplicable(ENDS_GIVEN)),
        ("Index", NotApplicable(ELEMENT)),
        ("Name", NotApplicable(ELEMENT)),
        ("Key", NotApplicable(ELEMENT)),
        ("Document", NotApplicable(ELEMENT)),
        ("Relationships", NotApplicable(ELEMENT)),
        ("KeyPointCount", NotApplicable(ELEMENT)),
        ("GetKeyPoint", NotApplicable(ELEMENT)),
        ("SetKeyPoint", NotApplicable(ELEMENT)),
        ("Range", NotApplicable(ELEMENT)),
        ("Select", NotApplicable(ELEMENT)),
        ("Copy", NotApplicable(ELEMENT)),
        ("Cut", NotApplicable(ELEMENT)),
        ("Delete", NotApplicable(ELEMENT)),
        ("Move", NotApplicable(ELEMENT)),
        ("Scale", NotApplicable(ELEMENT)),
        ("Rotate", NotApplicable(ELEMENT)),
        ("Mirror", NotApplicable(ELEMENT)),
        ("Duplicate", NotApplicable(ELEMENT)),
        ("Style", NotApplicable(SHOWN)),
        ("Layer", NotApplicable(SHOWN)),
        ("ZOrder", NotApplicable(SHOWN)),
        ("BringToFront", NotApplicable(SHOWN)),
        ("BringForward", NotApplicable(SHOWN)),
        ("SendToBack", NotApplicable(SHOWN)),
        ("SendBackward", NotApplicable(SHOWN)),
        ("SegmentedStyleCount", NotApplicable(SHOWN)),
        ("AddSegmentedStyle", NotApplicable(SHOWN)),
        ("GetSegmentedStyle", NotApplicable(SHOWN)),
        ("SetSegmentedStyle", NotApplicable(SHOWN)),
        ("RemoveSegmentedStyle", NotApplicable(SHOWN)),
        ("RemoveAllSegmentedStyles", NotApplicable(SHOWN)),
        ("RemoveAllSegmentedStylesBetween", NotApplicable(SHOWN)),
        ("Type", NotApplicable(OBJECT_TYPE)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
    ],
};
