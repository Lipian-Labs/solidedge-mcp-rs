// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_sketch` against the COM source of the tool, and its own shape.

use super::reasons::{PART, SUPPORT};
use super::*;
use crate::tool_members::manifest::Mark;
use crate::tool_members::manifest::checks::{Pairs, compare, shape_flaws, struct_body};
use crate::tool_members::source::found;

/// The file that draws the profile and its elements.
const DRAWING: &str = include_str!("../../../backend/com/modeling/sketch.rs");

/// The COM source of `se_sketch`: the profile and its elements, the construction lines of a
/// sketch on an angled plane, its frame, the relations and dimensions, the name of a
/// dimension, the clean-up, and the check for closed documents. Parts of these files also
/// serve `se_hole` and `se_sweep`, but every member they name is one `se_sketch` drives
/// itself.
const SOURCES: [&str; 7] = [
    DRAWING,
    include_str!("../../../backend/com/modeling/sketch/axes.rs"),
    include_str!("../../../backend/com/modeling/sketch/frame.rs"),
    include_str!("../../../backend/com/modeling/constrain.rs"),
    include_str!("../../../backend/com/modeling/naming.rs"),
    include_str!("../../../backend/com/modeling/unfinished.rs"),
    include_str!("../../../backend/com/modeling/closed.rs"),
];

/// The arc and circle adds: their label is built from two variables (`"{collection}.{member}"`),
/// so the source names the collection and the member in two separate strings.
const SPLIT_LABELS: [(&str, &str); 2] =
    [("Arcs2d", "AddByCenterStartEnd"), ("Circles2d", "AddByCenterRadius")];

/// The types of the manifest that are not in the part library.
const SUPPORT_TYPES: [&str; 7] =
    ["Lines2d", "Line2d", "Arcs2d", "Circles2d", "Relations2d", "Dimensions", "Dimension"];

/// The argument whose entries have fields of their own.
const NAMES: &str = "dimension_names";

/// Whether `argument` is a public field of `top`, or, written `list.field`, a field of
/// `nested`, the entries of [`NAMES`].
fn is_field(argument: &str, top: &str, nested: &str) -> bool {
    let has = |body: &str, name: &str| body.contains(&format!("pub {name}:"));
    match argument.split_once('.') {
        None => has(top, argument),
        Some((list, field)) => list == NAMES && has(top, list) && has(nested, field),
    }
}

/// The members the manifest marks used or offered that no `"Type.Member"` label names and no
/// `"Type.{member}"` template of their type covers. `compare` wants the type of a made
/// feature; the sketch sources read none through the feature list, so the profile set stands
/// in and changes nothing.
fn unnamed() -> Pairs {
    let types: Vec<&str> = SE_SKETCH.types.iter().map(|t| t.type_name).collect();
    let templated = found(&SOURCES, &types).templated;
    let sides = compare(&SE_SKETCH, &SOURCES, "ProfileSet");
    sides.unnamed.difference(&templated).cloned().collect()
}

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let split: Pairs = SPLIT_LABELS
        .iter()
        .map(|(collection, member)| (collection.to_ascii_lowercase(), member.to_ascii_lowercase()))
        .collect();
    assert_eq!(unnamed(), split);
    for (collection, member) in SPLIT_LABELS {
        assert!(DRAWING.contains(&format!("\"{collection}\"")), "{collection}");
        assert!(DRAWING.contains(&format!("\"{member}\"")), "{member}");
    }
}

#[test]
fn the_source_drives_nothing_else_on_the_types_of_the_manifest() {
    let sides = compare(&SE_SKETCH, &SOURCES, "ProfileSet");
    assert_eq!(sides.undriven, Pairs::new());
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    // `shape_flaws` takes one library; the only flaws left are the types of the other one.
    let other: Vec<String> =
        SUPPORT_TYPES.iter().map(|name| format!("{name} is in {SUPPORT}")).collect();
    assert_eq!(shape_flaws(&SE_SKETCH, PART), other);
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let top = struct_body(include_str!("../../../live/modeling.rs"), "SketchArgs");
    let nested = struct_body(include_str!("../../../live/variable_set.rs"), "DimensionNameArg");
    assert!(top.contains("pub dimension_names: Option<Vec<DimensionNameArg>>"), "{top}");
    assert!(nested.contains("pub name:"), "`DimensionNameArg` was not found");
    for t in SE_SKETCH.types {
        for (member, mark) in t.members {
            if let Mark::Offered(argument) = mark {
                assert!(is_field(argument, top, nested), "{}.{member}: {argument}", t.type_name);
            }
        }
    }
}
