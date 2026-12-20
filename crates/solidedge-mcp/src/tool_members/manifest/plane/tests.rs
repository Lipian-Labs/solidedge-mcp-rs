// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_plane` against the COM source of the tool, and its own shape.

use super::*;
use crate::tool_members::manifest::checks::{compare, shape_flaws, struct_body, unknown_arguments};

/// The COM source of `se_plane`.
const SOURCES: [&str; 1] = [include_str!("../../../backend/com/modeling/plane.rs")];

/// The manifest type of the plane the tool makes.
const MADE: &str = "RefPlane";

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare(&SE_PLANE, &SOURCES, MADE);
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_the_manifest_does_not_mark() {
    let sides = compare(&SE_PLANE, &SOURCES, MADE);
    assert!(sides.undriven.is_empty(), "{:#?}", sides.undriven);
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_PLANE, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/planes.rs"), "PlaneArgs");
    assert!(fields.contains("pub offset:"), "`PlaneArgs` was not found");
    let unknown = unknown_arguments(&SE_PLANE, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}

#[test]
fn the_other_adds_are_left_unlisted_so_they_count_as_missing() {
    let listed: Vec<&str> = REF_PLANES.members.iter().map(|(member, _)| *member).collect();
    let adds: Vec<&&str> = listed.iter().filter(|member| member.starts_with("Add")).collect();
    assert_eq!(adds, [&"AddParallelByDistance", &"AddAngularByAngle"]);
}

#[test]
fn both_adds_are_offered_by_the_argument_that_picks_them() {
    let marks = REF_PLANES.members;
    assert!(marks.contains(&("AddParallelByDistance", Offered("offset"))), "{marks:?}");
    assert!(marks.contains(&("AddAngularByAngle", Offered("angle"))), "{marks:?}");
    assert!(REF_PLANE.members.contains(&("GetNormal", Used)));
}
