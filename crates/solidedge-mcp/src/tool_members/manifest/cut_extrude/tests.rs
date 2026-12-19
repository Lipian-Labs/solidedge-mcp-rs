// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_cut_extrude` against the COM source of the tool, and its own shape.

use super::*;
use crate::tool_members::manifest::checks::{
    Sides, compare, shape_flaws, struct_body, unknown_arguments,
};

/// The COM source of `se_cut_extrude`: the add, the steps shared with the protrusions, the
/// body read and the feature list re-read.
const SOURCES: [&str; 4] = [
    include_str!("../../../backend/com/modeling/cutout.rs"),
    include_str!("../../../backend/com/modeling/feature.rs"),
    include_str!("../../../backend/com/modeling/volume.rs"),
    include_str!("../../../backend/com/features.rs"),
];

#[test]
fn the_manifest_drives_exactly_what_the_source_drives() {
    let sides = compare(&SE_CUT_EXTRUDE, &SOURCES, "ExtrudedCutout");
    assert_eq!(sides, Sides::default());
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_CUT_EXTRUDE, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/cutouts.rs"), "CutExtrudeArgs");
    assert!(fields.contains("pub distance:"), "`CutExtrudeArgs` was not found");
    let unknown = unknown_arguments(&SE_CUT_EXTRUDE, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
