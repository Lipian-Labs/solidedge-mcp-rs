// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_hole` against the COM source of the tool, and its own shape.

use std::collections::HashSet;

use super::*;
use crate::tool_members::manifest::Mark;
use crate::tool_members::source::mismatches;

/// The COM source of `se_hole`.
const SOURCES: [&str; 8] = [
    include_str!("../../../backend/com/modeling/hole.rs"),
    include_str!("../../../backend/com/modeling/hole/data.rs"),
    include_str!("../../../backend/com/modeling/hole/options.rs"),
    include_str!("../../../backend/com/modeling/hole/pipe.rs"),
    include_str!("../../../backend/com/modeling/hole/taper.rs"),
    include_str!("../../../backend/com/modeling/hole/thread.rs"),
    include_str!("../../../backend/com/modeling/hole/tolerance.rs"),
    include_str!("../../../backend/com/modeling/hole/locate.rs"),
];

#[test]
fn the_manifest_drives_exactly_what_the_source_drives() {
    let found = mismatches(&SE_HOLE, &SOURCES);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let mut types = HashSet::new();
    for t in SE_HOLE.types {
        assert!(types.insert(t.type_name.to_ascii_lowercase()), "{}", t.type_name);
        assert_eq!(t.library, PART);
        let mut members = HashSet::new();
        for (member, _) in t.members {
            let fresh = members.insert(member.to_ascii_lowercase());
            assert!(fresh, "{}.{member}", t.type_name);
        }
    }
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let arguments = [
        "at",
        "kind",
        "diameter",
        "taper",
        "diameter_at",
        "counterbore_diameter",
        "counterbore_depth",
        "countersink_diameter",
        "countersink_angle",
        "standard",
        "size",
        "thread_depth",
        "left_handed",
        "physical_thread",
        "cut_diameter",
        "thread_clearance",
        "depth",
        "through_all",
        "through_next",
        "from_plane",
        "bottom_angle",
        "depth_to",
        "start_chamfer",
        "end_chamfer",
        "neck_chamfer",
        "tolerances",
    ];
    let holes = include_str!("../../../live/holes.rs");
    for t in SE_HOLE.types {
        for (member, mark) in t.members {
            if let Mark::Offered(argument) = mark {
                assert!(arguments.contains(argument), "{}.{member}: {argument}", t.type_name);
                let field = format!("pub {argument}:");
                assert!(holes.contains(&field), "`HoleArgs` has no `{argument}`");
            }
        }
    }
}
