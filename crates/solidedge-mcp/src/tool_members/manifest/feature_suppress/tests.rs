// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_feature_suppress` against the COM source of the tool, and its own
//! shape.

use super::*;
use crate::tool_members::manifest::checks::{
    Pairs, compare_named, shape_flaws, struct_body, unknown_arguments,
};

/// The COM source of `se_feature_suppress`: the tool, and the reader of `se_variables`, whose
/// entry name it uses for the suppress variable.
const SOURCES: [&str; 2] = [
    include_str!("../../../backend/com/modeling/suppress.rs"),
    include_str!("../../../backend/com/variables.rs"),
];

/// How the source labels the suppress variable where it reads its name: as any entry of the
/// variable table.
const NAMES: [(&str, &str); 1] = [("Variable", "SuppressVariable")];

/// What `se_variables` reads of an entry in `variables.rs`, and this tool does not.
const OF_SE_VARIABLES: [&str; 3] = ["expose", "exposename", "type"];

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare_named(&SE_FEATURE_SUPPRESS, &SOURCES, &NAMES);
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_else_but_what_se_variables_reads() {
    let expected: Pairs = OF_SE_VARIABLES
        .iter()
        .map(|member| ("suppressvariable".to_owned(), (*member).to_owned()))
        .collect();
    let sides = compare_named(&SE_FEATURE_SUPPRESS, &SOURCES, &NAMES);
    assert_eq!(sides.undriven, expected);
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    let flaws = shape_flaws(&SE_FEATURE_SUPPRESS, PART);
    assert!(flaws.is_empty(), "{flaws:#?}");
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/suppress.rs"), "FeatureSuppressArgs");
    assert!(fields.contains("pub suppressed:"), "`FeatureSuppressArgs` was not found");
    let unknown = unknown_arguments(&SE_FEATURE_SUPPRESS, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
