// SPDX-License-Identifier: MIT OR Apache-2.0
//! The exposure and comment of `se_variable_set`: which arguments go together, the dry run
//! and the answer's lines, without Solid Edge. Every name is invented; expected text is
//! written by hand.

use super::*;
use crate::backend::modeling::{DocId, Registered};
use crate::backend::variable_set::{
    Change, EntryState, Scan, SetAction, ValueUnits, VariableRefusal,
};
use crate::live::variable_set::{ValueUnitsArg, prepare_variable_set, set_summary, set_text};

fn reg() -> Registered {
    Registered { documents: vec![DocId(1)], ..Registered::default() }
}

/// Arguments for Width with the three marks and nothing else.
fn args(expose: Option<bool>, expose_name: Option<&str>, comment: Option<&str>) -> VariableSetArgs {
    VariableSetArgs {
        document: "doc-1".to_owned(),
        name: "Width".to_owned(),
        formula: None,
        value: None,
        units: None,
        expose,
        expose_name: expose_name.map(str::to_owned),
        comment: comment.map(str::to_owned),
        min: None,
        max: None,
        min_exclusive: None,
        max_exclusive: None,
        allowed: None,
        clear_limit: None,
        dry_run: None,
    }
}

fn spec(change: Change, marks: Marks) -> VariableSetSpec {
    VariableSetSpec::new(DocId(1), "Width", change).unwrap().with_marks(marks)
}

fn state(exposed: bool, name: &str, comment: &str) -> MarksState {
    MarksState {
        exposed: Some(exposed),
        expose_name: Some(name.to_owned()),
        comment: Some(comment.to_owned()),
    }
}

/// The answer to a request for `marks` alone that went as `done` says.
fn answer(marks: Marks, done: MarksDone) -> Result<String, String> {
    let entry = EntryState {
        name: "Width".to_owned(),
        value: Some(0.0508),
        formula: Some(String::new()),
        units: Some(1),
    };
    let result = SetResult { entry: Some(entry), marks: Some(done), ..SetResult::default() };
    let done = VariableSetDone {
        name: "Width".to_owned(),
        action: SetAction::Edited,
        scan: Scan { read: 2, total: Some(2), dimensions: true },
        outcome: Ok(result),
    };
    set_text(&spec(Change::Keep, marks), &done)
}

/// A put on an entry that was not exposed and had no exposed name or comment before.
fn put(after: MarksState) -> MarksDone {
    put_on(state(false, "", ""), after)
}

fn put_on(before: MarksState, after: MarksState) -> MarksDone {
    MarksDone::Put { before, after, refused: Vec::new() }
}

/// The answer when the exposure check refused with `block`, for a value with an exposed name.
fn blocked(block: ExposeBlock) -> String {
    let marks = Marks::new(None, Some("Tube OD"), None).unwrap();
    let change = Change::Value { value: 3.0, units: ValueUnits::Inch };
    let done = VariableSetDone {
        name: "Width".to_owned(),
        action: SetAction::Edited,
        scan: Scan { read: 2, total: Some(2), dimensions: true },
        outcome: Err(VariableRefusal::Exposure(block)),
    };
    set_text(&spec(change, marks), &done).unwrap_err()
}

#[test]
fn marks_alone_or_with_a_change_are_taken() {
    let alone = [
        args(Some(true), None, None),
        args(Some(false), None, None),
        args(None, Some(" Tube OD "), None),
        args(Some(true), Some("Tube OD"), Some("Outer size")),
        args(None, None, Some("")),
    ];
    for a in alone {
        let spec = prepare_variable_set(&a, &reg()).unwrap();
        assert_eq!(spec.change, Change::Keep, "{a:?}");
        assert!(!spec.marks.is_empty(), "{a:?}");
    }
    let mut with_formula = args(None, Some(" Tube OD "), Some("Outer size"));
    with_formula.formula = Some("Height/2".to_owned());
    let spec = prepare_variable_set(&with_formula, &reg()).unwrap();
    assert_eq!(spec.change, Change::Formula("Height/2".to_owned()));
    assert_eq!(spec.marks, Marks::new(None, Some("Tube OD"), Some("Outer size")).unwrap());
    let mut with_value = args(Some(false), None, None);
    (with_value.value, with_value.units) = (Some(2.0), Some(ValueUnitsArg::In));
    let spec = prepare_variable_set(&with_value, &reg()).unwrap();
    assert_eq!(spec.marks.expose, Some(false));
}

#[test]
fn refused_combinations_say_why() {
    let mut units_only = args(Some(true), None, None);
    units_only.units = Some(ValueUnitsArg::Mm);
    let long = "n".repeat(65);
    let cases = [
        (args(None, None, None), "or, for a variable that exists, `expose`, `expose_name`"),
        (units_only, "`units` goes with `formula` or `value`"),
        (args(Some(false), Some("Tube OD"), None), "does not go with `expose: false`"),
        (args(None, Some("  "), None), "`expose_name` is blank"),
        (args(None, Some(&long), None), "`expose_name` is longer than 64 characters"),
        (args(None, Some("Tube\u{7}OD"), None), "`expose_name` holds a control character"),
        (args(None, None, Some(&"c".repeat(257))), "`comment` is longer than 256 characters"),
        (args(None, None, Some("two\nlines")), "`comment` holds a control character"),
    ];
    for (a, expected) in cases {
        let err = prepare_variable_set(&a, &reg()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn the_dry_run_says_what_would_be_put() {
    let named = Marks::new(None, Some("Tube OD"), Some("Outer size")).unwrap();
    let text = set_summary(&spec(Change::Keep, named.clone()));
    for part in [
        "Width in doc-1 would keep its value and formula; it must be an existing variable or \
         named dimension.",
        " `ExposeName` would be put to \"Tube OD\", which exposes it; before anything is \
         changed, the exposed names of the other entries are read, and a name one of them has \
         is refused.",
        " Its comment would be set to \"Outer size\".",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let with_formula = set_summary(&spec(Change::Formula("Height / 2".into()), named));
    assert!(with_formula.starts_with("Width in doc-1 would get the formula"), "{with_formula}");
    assert!(with_formula.contains("loops between formulas. `ExposeName` would be put"));
    let cases = [
        (Marks::new(Some(true), None, None), " `Expose` would be put to 1: it is exposed under"),
        (Marks::new(Some(false), None, None), " `Expose` would be put to 0: it is no longer"),
        (Marks::new(None, None, Some("")), " Its comment would be cleared."),
    ];
    for (marks, expected) in cases {
        let text = set_summary(&spec(Change::Keep, marks.unwrap()));
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let unexposed = set_summary(&spec(Change::Keep, Marks::new(Some(false), None, None).unwrap()));
    assert!(!unexposed.contains("other entries"), "{unexposed}");
}

#[test]
fn what_was_put_is_said_from_the_read_back() {
    let cases = [
        ((None, Some("Tube OD"), None), state(true, "Tube OD", ""), "Exposed as \"Tube OD\".\n"),
        ((Some(true), None, None), state(true, "Width", ""), "Exposed as \"Width\".\n"),
        (
            (Some(false), None, None),
            state(false, "Tube OD", ""),
            "No longer exposed; its exposed name \"Tube OD\" is kept.\n",
        ),
        ((Some(false), None, None), state(false, "", ""), "No longer exposed.\n"),
        (
            (None, None, Some("Outer size")),
            state(false, "", "Outer size"),
            "Comment set to \"Outer size\".\n",
        ),
        ((None, None, Some("")), state(true, "Tube OD", ""), "Comment cleared.\n"),
    ];
    for ((expose, name, comment), after, expected) in cases {
        let marks = Marks::new(expose, name, comment).unwrap();
        let text = answer(marks, put(after)).unwrap();
        let start = "Width in doc-1 keeps its value and formula.\nNow: Width = 0.050800000 m";
        assert!(text.starts_with(start), "{text}");
        assert!(text.ends_with(expected), "{expected}: {text}");
        assert!(!text.contains("loop check") && !text.contains("volume"), "{text}");
    }
    let both = Marks::new(None, Some("Tube OD"), Some("Outer size")).unwrap();
    let text = answer(both, put(state(true, "Tube OD", "Outer size"))).unwrap();
    assert!(text.ends_with("Exposed as \"Tube OD\".\nComment set to \"Outer size\".\n"), "{text}");
}

#[test]
fn a_read_back_that_differs_is_an_error_that_says_what_solid_edge_holds() {
    let unknown = MarksState::default();
    let cases = [
        (
            (None, Some("Tube OD"), None),
            state(true, "Tube", ""),
            "Not as asked: Solid Edge exposes it as \"Tube\", not as \"Tube OD\".",
        ),
        (
            (Some(true), None, None),
            state(false, "Tube OD", ""),
            "Not as asked: Solid Edge does not report it as exposed; its exposed name is \"Tube \
             OD\".",
        ),
        (
            (Some(false), None, None),
            state(true, "Tube OD", ""),
            "Not as asked: Solid Edge still exposes it as \"Tube OD\".",
        ),
        ((Some(false), None, None), unknown.clone(), "could not be read back."),
        (
            (None, None, Some("Outer size")),
            state(false, "", "Old"),
            "Not as asked: Solid Edge holds the comment \"Old\".",
        ),
        (
            (None, None, Some("Outer size")),
            state(false, "", ""),
            "Not as asked: Solid Edge holds no comment.",
        ),
        ((None, None, Some("")), unknown, "The comment could not be read back."),
    ];
    for ((expose, name, comment), after, expected) in cases {
        let marks = Marks::new(expose, name, comment).unwrap();
        let text = answer(marks, put(after)).unwrap_err();
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_refused_put_is_an_error_even_when_the_read_back_agrees() {
    let marks = Marks::new(None, None, Some("")).unwrap();
    let done = MarksDone::Put {
        before: MarksState::default(),
        after: state(false, "", ""),
        refused: vec!["Variable.SetComment failed: refused".to_owned()],
    };
    let text = answer(marks, done).unwrap_err();
    assert!(text.contains("Solid Edge refused: Variable.SetComment failed: refused."), "{text}");
}

#[test]
fn an_exposure_that_cannot_be_checked_or_is_taken_is_refused_with_nothing_changed() {
    let cases = [
        (
            ExposeBlock::Taken { name: "Tube OD".to_owned(), by: "TubeOD".to_owned() },
            "Refused: \"Tube OD\" is already the exposed name of TubeOD, and Solid Edge takes an \
             exposed name once. Give another `expose_name`. Nothing was sent to Solid Edge and \
             nothing changed.\n",
        ),
        (
            ExposeBlock::Unchecked { read: 1000, total: Some(1500) },
            "Refused: 1000 of the 1500 entries of the variable table answered whether they are \
             exposed and under which name, so a name that is in use could not be ruled out, and \
             Solid Edge shows a message box for one. Nothing was sent to Solid Edge and nothing \
             changed.\n",
        ),
        (
            ExposeBlock::Unchecked { read: 0, total: None },
            "Refused: the entries of the variable table could not be listed, so an exposed name \
             that is in use could not be ruled out",
        ),
        (
            ExposeBlock::OwnNameUnread,
            "Refused: the exposed name Width has now could not be read, so the name `expose: \
             true` would expose it under is not known. Give `expose_name`. Nothing was sent",
        ),
    ];
    for (block, expected) in cases {
        let text = blocked(block);
        assert!(text.starts_with(expected), "{expected}: {text}");
        assert!(!text.contains("Edited"), "{text}");
    }
}

#[test]
fn an_entry_not_found_again_is_an_error() {
    let marks = Marks::new(None, Some("Tube OD"), None).unwrap();
    let text = answer(marks, MarksDone::NotFound).unwrap_err();
    assert!(text.contains("The entry could not be found again after the change."), "{text}");
}

#[test]
fn expose_alone_must_read_back_the_name_it_implies() {
    let unread = |exposed| MarksState { exposed: Some(exposed), ..MarksState::default() };
    let cases = [
        (state(false, "Old", ""), state(true, "Old", ""), Ok("Exposed as \"Old\".\n")),
        (state(false, "", ""), state(true, "Width", ""), Ok("Exposed as \"Width\".\n")),
        (
            state(false, "", ""),
            state(true, "", ""),
            Err("Not as asked: Solid Edge exposes it as an empty name, not as \"Width\"."),
        ),
        (
            state(false, "", ""),
            unread(true),
            Err("Solid Edge exposes it as a name that could not be read back, not as \"Width\"."),
        ),
        (
            state(false, "Old", ""),
            state(true, "Width", ""),
            Err("Not as asked: Solid Edge exposes it as \"Width\", not as \"Old\"."),
        ),
        (
            unread(false),
            state(true, "Width", ""),
            Err("the exposed name it had before could not be read, so the name could not be \
                 checked; Solid Edge exposes it as \"Width\"."),
        ),
    ];
    for (before, after, expected) in cases {
        let marks = Marks::new(Some(true), None, None).unwrap();
        let text = answer(marks, put_on(before, after));
        match expected {
            Ok(line) => assert!(text.clone().unwrap().ends_with(line), "{line}: {text:?}"),
            Err(line) => assert!(text.clone().unwrap_err().contains(line), "{line}: {text:?}"),
        }
    }
}

#[test]
fn a_name_that_is_not_there_is_refused_and_marks_not_reported_are_an_error() {
    let marks = Marks::new(Some(true), None, None).unwrap();
    let scan = Scan { read: 2, total: Some(2), dimensions: true };
    let mut done = VariableSetDone {
        name: "Height".to_owned(),
        action: SetAction::Added,
        scan,
        outcome: Err(VariableRefusal::NotThere),
    };
    let text = set_text(&spec(Change::Keep, marks.clone()), &done).unwrap_err();
    let expected = "Refused: doc-1 has no variable or named dimension Height, and `expose`, \
                    `expose_name` and `comment` are for one that exists.";
    assert!(text.starts_with(expected), "{text}");
    done.outcome = Ok(SetResult::default());
    let text = set_text(&spec(Change::Formula("1 in".into()), marks), &done).unwrap_err();
    assert!(text.contains("The exposure and the comment were not reported."), "{text}");
    let plain = set_text(&spec(Change::Formula("1 in".into()), Marks::default()), &done);
    assert!(plain.is_ok(), "{plain:?}");
}
