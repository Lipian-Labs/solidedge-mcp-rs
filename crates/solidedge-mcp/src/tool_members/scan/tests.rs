// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`judge`] on invented types and members: counts per mark, missing members, names the index
//! does not have, members listed twice, and case-insensitive names.

use super::*;

/// The members the index lists for the invented `Widget`.
fn listed(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The invented `Widget` of `DemoLib`, listing `members`.
fn widget(members: &'static [(&'static str, Mark)]) -> TypeManifest {
    TypeManifest { library: "DemoLib", type_name: "Widget", members }
}

/// A problem of the invented tool's `Widget`.
fn problem(flaw: Flaw) -> Problem {
    Problem { tool: "se_widget", library: "DemoLib", type_name: "Widget", flaw }
}

#[test]
fn every_mark_is_counted_and_the_rest_is_missing() {
    let manifest = widget(&[
        ("Size", Mark::Used),
        ("Spin", Mark::Offered("turns")),
        ("Colour", Mark::Offered("colour")),
        ("Application", Mark::NotApplicable("every object has it")),
    ]);
    let index = listed(&["Application", "Colour", "Delete", "Size", "Spin", "Stamp"]);
    let (counts, problems) = judge("se_widget", &manifest, &index);
    assert_eq!(
        counts,
        TypeCounts {
            type_name: "Widget",
            in_index: true,
            members: 6,
            used: 1,
            offered: 2,
            not_applicable: 1,
            missing: listed(&["Delete", "Stamp"]),
        }
    );
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn a_member_the_index_does_not_have_is_a_problem_and_not_counted() {
    let manifest = widget(&[("Size", Mark::Used), ("Wobble", Mark::Offered("wobble"))]);
    let (counts, problems) = judge("se_widget", &manifest, &listed(&["Size", "Spin"]));
    assert_eq!((counts.used, counts.offered), (1, 0));
    assert_eq!(counts.missing, listed(&["Spin"]));
    assert_eq!(problems, vec![problem(Flaw::UnknownMember("Wobble"))]);
    assert_eq!(
        problems.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["se_widget lists Widget.Wobble, which the index does not have"]
    );
}

#[test]
fn a_member_listed_twice_is_reported_and_counted_once() {
    let manifest = widget(&[("Size", Mark::Used), ("size", Mark::Offered("size"))]);
    let (counts, problems) = judge("se_widget", &manifest, &listed(&["Size"]));
    assert_eq!((counts.used, counts.offered, counts.missing.len()), (1, 0, 0));
    assert_eq!(problems, vec![problem(Flaw::ListedTwice("size"))]);
    assert_eq!(problems[0].to_string(), "se_widget lists Widget.size more than once");
}

#[test]
fn names_match_whatever_their_case() {
    let manifest = widget(&[("SIZE", Mark::Used), ("spin", Mark::NotApplicable("generic"))]);
    let (counts, problems) = judge("se_widget", &manifest, &listed(&["Size", "Spin", "Stamp"]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!((counts.used, counts.not_applicable), (1, 1));
    // The missing names keep the index's spelling.
    assert_eq!(counts.missing, listed(&["Stamp"]));
}

#[test]
fn an_unknown_type_is_worded_with_its_library() {
    assert_eq!(
        problem(Flaw::UnknownType).to_string(),
        "se_widget drives the type DemoLib.Widget, which the index does not have"
    );
    let absent = TypeCounts::absent("Widget");
    assert!(!absent.in_index);
    assert_eq!((absent.members, absent.missing.len()), (0, 0));
}
