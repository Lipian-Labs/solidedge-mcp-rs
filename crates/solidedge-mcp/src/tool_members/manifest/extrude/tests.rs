// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_extrude` against the COM source of the tool, and its own shape.

use super::*;
use crate::tool_members::manifest::checks::{
    compare, of_other, shape_flaws, struct_body, unknown_arguments,
};
use crate::tool_members::manifest::revolve::SE_REVOLVE;

/// The COM source of `se_extrude`: the add, the through-all, through-next and from/to adds with
/// their check, the planes of a from/to add, the body re-read and the feature list re-read.
const SOURCES: [&str; 5] = [
    include_str!("../../../backend/com/modeling/feature.rs"),
    include_str!("../../../backend/com/modeling/extent.rs"),
    include_str!("../../../backend/com/modeling/from_to.rs"),
    include_str!("../../../backend/com/modeling/volume.rs"),
    include_str!("../../../backend/com/features.rs"),
];

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare(&SE_EXTRUDE, &SOURCES, "ExtrudedProtrusion");
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_else_but_what_se_revolve_drives() {
    // `feature.rs` also holds `se_revolve`, whose first feature goes through `Models` too.
    let of_revolve = of_other(&SE_EXTRUDE, &SE_REVOLVE);
    assert!(!of_revolve.is_empty(), "`se_revolve` drives nothing of its own on `Models`");
    let sides = compare(&SE_EXTRUDE, &SOURCES, "ExtrudedProtrusion");
    assert_eq!(sides.undriven, of_revolve);
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_EXTRUDE, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/modeling.rs"), "ExtrudeArgs");
    assert!(fields.contains("pub distance:"), "`ExtrudeArgs` was not found");
    for argument in ["pub through_next:", "pub through_all:", "pub from_plane:", "pub to_plane:"] {
        assert!(fields.contains(argument), "`ExtrudeArgs` has no `{argument}`");
    }
    let unknown = unknown_arguments(&SE_EXTRUDE, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
