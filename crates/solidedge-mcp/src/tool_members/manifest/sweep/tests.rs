// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_sweep` against the COM source of the tool, and its own shape.

use super::*;
use crate::tool_members::manifest::checks::{
    compare, of_other, shape_flaws, struct_body, unknown_arguments,
};
use crate::tool_members::manifest::extrude::SE_EXTRUDE;
use crate::tool_members::manifest::revolve::SE_REVOLVE;

/// The COM source of `se_sweep`: the path, the add and the look at the new feature, the steps
/// shared with the other protrusions, the body re-read and the feature list re-read.
const SOURCES: [&str; 4] = [
    include_str!("../../../backend/com/modeling/sweep.rs"),
    include_str!("../../../backend/com/modeling/feature.rs"),
    include_str!("../../../backend/com/modeling/volume.rs"),
    include_str!("../../../backend/com/features.rs"),
];

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare(&SE_SWEEP, &SOURCES, "SweptProtrusion");
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_else_but_what_the_other_protrusions_drive() {
    // `feature.rs` also holds `se_extrude` and `se_revolve`, whose first features go through
    // `Models` too.
    let mut of_others = of_other(&SE_SWEEP, &SE_EXTRUDE);
    assert!(!of_others.is_empty(), "`se_extrude` drives nothing of its own on `Models`");
    let of_revolve = of_other(&SE_SWEEP, &SE_REVOLVE);
    assert!(!of_revolve.is_empty(), "`se_revolve` drives nothing of its own on `Models`");
    of_others.extend(of_revolve);
    let sides = compare(&SE_SWEEP, &SOURCES, "SweptProtrusion");
    assert_eq!(sides.undriven, of_others);
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_SWEEP, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/sweep.rs"), "SweepArgs");
    assert!(fields.contains("pub path:"), "`SweepArgs` was not found");
    let unknown = unknown_arguments(&SE_SWEEP, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
