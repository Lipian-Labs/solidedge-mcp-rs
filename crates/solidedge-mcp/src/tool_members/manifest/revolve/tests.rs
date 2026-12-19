// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_revolve` against the COM source of the tool, and its own shape.

use super::*;
use crate::tool_members::manifest::checks::{
    compare, of_other, shape_flaws, struct_body, unknown_arguments,
};
use crate::tool_members::manifest::extrude::SE_EXTRUDE;

/// The COM source of `se_revolve`: the add, the body re-read and the feature list re-read.
const SOURCES: [&str; 3] = [
    include_str!("../../../backend/com/modeling/feature.rs"),
    include_str!("../../../backend/com/modeling/volume.rs"),
    include_str!("../../../backend/com/features.rs"),
];

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare(&SE_REVOLVE, &SOURCES, "RevolvedProtrusion");
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_else_but_what_se_extrude_drives() {
    // `feature.rs` also holds `se_extrude`, whose first feature goes through `Models` too.
    let of_extrude = of_other(&SE_REVOLVE, &SE_EXTRUDE);
    assert!(!of_extrude.is_empty(), "`se_extrude` drives nothing of its own on `Models`");
    let sides = compare(&SE_REVOLVE, &SOURCES, "RevolvedProtrusion");
    assert_eq!(sides.undriven, of_extrude);
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_REVOLVE, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/modeling.rs"), "RevolveArgs");
    assert!(fields.contains("pub angle_deg:"), "`RevolveArgs` was not found");
    let unknown = unknown_arguments(&SE_REVOLVE, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
