// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_variable_set` against the COM source of the tool, and its own shape.

use super::dimension::FRAMEWORK_SUPPORT;
use super::*;
use crate::tool_members::manifest::checks::{
    Pairs, compare_named, shape_flaws, struct_body, unknown_arguments,
};

/// The COM source of `se_variable_set`: the tool, its exposure and comment, its limit, and the
/// reader of `se_variables`, whose query arguments, entry name and exposure read it uses.
const SOURCES: [&str; 4] = [
    include_str!("../../../backend/com/modeling/variable.rs"),
    include_str!("../../../backend/com/modeling/variable/marks.rs"),
    include_str!("../../../backend/com/modeling/variable/limits.rs"),
    include_str!("../../../backend/com/variables.rs"),
];

/// The limit members the source labels `Variable.` as every entry's, which only a variable has
/// or the tool calls only on one: a named dimension has no `HasVariableLimit`, and the tool
/// puts no limit on it.
const LIMITS_OF_A_VARIABLE: [&str; 7] = [
    "clearlimitsordiscretevalues",
    "getvaluediscretevalues",
    "getvalueoutofrange",
    "getvaluerangevalues",
    "hasvariablelimit",
    "setvaluediscretevalues",
    "setvaluerangevalues",
];

/// How the source labels the types: an entry is `Variable` whether it is a variable or a
/// dimension, and the list a query answers is read under the labels of `Variables`.
const NAMES: [(&str, &str); 3] =
    [("Variable", "variable"), ("Variable", "Dimension"), ("Variables", "VariableList")];

/// What `se_variables` reads of an entry in `variables.rs`, and this tool does not: the
/// entry's kind. `Expose` and `ExposeName`, which that file reads too, are offered here.
const OF_SE_VARIABLES: [&str; 1] = ["type"];

/// The members of `Variables` this tool calls, which the labels shared with the list name for
/// the list too; `Count` and `Item` are the list's own.
const OF_THE_TABLE: [&str; 4] = ["add", "edit", "query", "translate"];

/// A pair of lower-case names.
fn pair(type_name: &str, member: &str) -> (String, String) {
    (type_name.to_owned(), member.to_owned())
}

#[test]
fn every_used_or_offered_member_is_named_in_the_source() {
    let sides = compare_named(&SE_VARIABLE_SET, &SOURCES, &NAMES);
    assert!(sides.unnamed.is_empty(), "{:#?}", sides.unnamed);
}

#[test]
fn the_source_drives_nothing_else_but_what_se_variables_reads_and_the_limits() {
    let mut expected = Pairs::new();
    for member in OF_SE_VARIABLES {
        expected.insert(pair("variable", member));
        expected.insert(pair("dimension", member));
    }
    for member in OF_THE_TABLE {
        expected.insert(pair("variablelist", member));
    }
    for member in LIMITS_OF_A_VARIABLE {
        expected.insert(pair("dimension", member));
    }
    let sides = compare_named(&SE_VARIABLE_SET, &SOURCES, &NAMES);
    assert_eq!(sides.undriven, expected);
}

#[test]
fn the_manifest_lists_each_type_once_and_each_member_once() {
    // `Dimension` is the one type of another library; nothing else is flawed.
    let flaws = shape_flaws(&SE_VARIABLE_SET, FRAMEWORK);
    assert_eq!(flaws, [format!("Dimension is in {FRAMEWORK_SUPPORT}")]);
}

#[test]
fn every_offered_member_names_an_argument_of_the_tool() {
    let fields = struct_body(include_str!("../../../live/variable_set.rs"), "VariableSetArgs");
    assert!(fields.contains("pub formula:"), "`VariableSetArgs` was not found");
    let unknown = unknown_arguments(&SE_VARIABLE_SET, fields);
    assert!(unknown.is_empty(), "{unknown:#?}");
}
