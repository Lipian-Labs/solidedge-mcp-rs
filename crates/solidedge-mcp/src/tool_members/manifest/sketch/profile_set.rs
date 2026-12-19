// SPDX-License-Identifier: MIT OR Apache-2.0
//! `ProfileSet` in the manifest of `se_sketch`.

use super::reasons::{OBJECT_TYPE, PART};
use crate::tool_members::manifest::Mark::{NotApplicable, Used};
use crate::tool_members::manifest::{BOOKKEEPING, TypeManifest};

/// The reason given for the events of a profile set.
const EVENTS: &str = "events of a sketch recompute; a tool call does not listen";

/// One profile set: the outermost object of a sketch. The tool takes its profiles, asks it
/// whether the sketch is under-defined, and deletes it when the sketch fails.
pub(super) const PROFILE_SET: TypeManifest = TypeManifest {
    library: PART,
    type_name: "ProfileSet",
    members: &[
        ("Profiles", Used),
        ("IsUnderDefined", Used),
        ("Delete", Used),
        ("Type", NotApplicable(OBJECT_TYPE)),
        ("SketchRecomputeEvents", NotApplicable(EVENTS)),
        ("Application", NotApplicable(BOOKKEEPING)),
        ("Parent", NotApplicable(BOOKKEEPING)),
        ("AttributeSets", NotApplicable(BOOKKEEPING)),
        ("IsAttributeSetPresent", NotApplicable(BOOKKEEPING)),
    ],
};
