// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_cut_revolve` against the COM source of the tool, and its own shape.

use super::*;
use crate::tool_members::manifest::checks::{
    compare, of_other, shape_flaws, struct_body, unknown_arguments,
};
use crate::tool_members::manifest::cut_extrude::SE_CUT_EXTRUDE;

/// The COM source of `se_cut_revolve`: the add, the steps shared with the protrusions, the
/// body read and the feature list re-read.
const SOURCES: [&str; 4] = [
    include_str!("../../../backend/com/modeling/cutout.rs"),
    include_str!("../../../backend/com/modeling/feature.rs"),
    include_str!("../../../backend/com/modeling/volume.rs"),
    include_str!("../../../backend/com/features.rs"),
];

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare(&SE_CUT_REVOLVE, &SOURCES, "RevolvedCutout");
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_else_but_what_se_cut_extrude_drives() {
    // `cutout.rs` also holds `se_cut_extrude`. The two cuts list no type in common today, so
    // nothing of the other is expected; a type both come to list is allowed for by itself.
    let sides = compare(&SE_CUT_REVOLVE, &SOURCES, "RevolvedCutout");
    assert_eq!(sides.undriven, of_other(&SE_CUT_REVOLVE, &SE_CUT_EXTRUDE));
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_CUT_REVOLVE, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    // `CutRevolveArgs` is `RevolveArgs` under another name; the fields are in `modeling.rs`.
    let alias = "pub type CutRevolveArgs = RevolveArgs;";
    assert!(include_str!("../../../live/cutouts.rs").contains(alias), "`{alias}` was not found");
    let fields = struct_body(include_str!("../../../live/modeling.rs"), "RevolveArgs");
    assert!(fields.contains("pub angle_deg:"), "`RevolveArgs` was not found");
    let unknown = unknown_arguments(&SE_CUT_REVOLVE, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
