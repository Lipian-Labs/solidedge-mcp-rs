// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit of `se_variable_set`: which arguments go together, the dry run, the refusals and
//! the answer's lines, without Solid Edge. Every name is invented; expected text is written by
//! hand.

use super::*;
use crate::backend::modeling::{DocId, Registered};
use crate::backend::variable_set::limits::{End, Range};
use crate::backend::variable_set::{
    EntryState, Scan, SetAction, UNITS_DISTANCE, VariableRefusal, VariableSetDone,
};
use crate::live::variable_set::{prepare_variable_set, set_summary, set_text};

/// Metres per inch.
const IN: f64 = 0.0254;

fn reg() -> Registered {
    Registered { documents: vec![DocId(1)], ..Registered::default() }
}

/// Arguments for Width with nothing asked.
fn args() -> VariableSetArgs {
    VariableSetArgs {
        document: "doc-1".to_owned(),
        name: "Width".to_owned(),
        formula: None,
        value: None,
        units: None,
        expose: None,
        expose_name: None,
        comment: None,
        min: None,
        max: None,
        min_exclusive: None,
        max_exclusive: None,
        allowed: None,
        clear_limit: None,
        dry_run: None,
    }
}

/// A range of 1 in to 3 in, both ends allowed.
fn one_to_three() -> Limit {
    let end = |value| End { value, exclusive: false };
    Limit::Range(Range::Both(end(IN), end(3.0 * IN)))
}

fn put(limit: Limit) -> Option<LimitAsk> {
    Some(LimitAsk::Put { limit, units: ValueUnits::Inch })
}

fn spec(change: Change, limit: Option<LimitAsk>) -> VariableSetSpec {
    let spec = VariableSetSpec::new(DocId(1), "Width", change).unwrap();
    spec.with_limit(limit).unwrap().with_units(Some(ValueUnits::Inch))
}

fn entry(value: f64) -> EntryState {
    EntryState {
        name: "Width".to_owned(),
        value: Some(value),
        formula: Some(String::new()),
        units: Some(UNITS_DISTANCE),
    }
}

fn done(outcome: Result<SetResult, VariableRefusal>) -> VariableSetDone {
    let scan = Scan { read: 2, total: Some(2), dimensions: true };
    VariableSetDone { name: "Width".to_owned(), action: SetAction::Edited, scan, outcome }
}

/// A limit step that put nothing, or sent the limit asked without a refusal, and read back
/// `after`.
fn limit_done(sent: bool, after: LimitState) -> Option<LimitDone> {
    let put = sent.then_some(LimitPut::Sent { refused: None });
    Some(LimitDone { put, after, cleared_first: false })
}

/// The answer to `spec` when Width reads back at `value` and the limit step went as `limit`.
fn answer(spec: &VariableSetSpec, value: f64, limit: Option<LimitDone>) -> Result<String, String> {
    let result = SetResult { entry: Some(entry(value)), limit, ..SetResult::default() };
    set_text(spec, &done(Ok(result)))
}

#[test]
fn a_limit_alone_needs_units_and_comes_with_a_value_or_formula() {
    let mut alone = args();
    (alone.min, alone.max, alone.units) = (Some(1.0), Some(3.0), Some(ValueUnitsArg::In));
    let spec = prepare_variable_set(&alone, &reg()).unwrap();
    assert_eq!((spec.change.clone(), spec.limit.clone()), (Change::Keep, put(one_to_three())));
    assert_eq!(spec.units, Some(ValueUnits::Inch));
    let mut with_value = alone.clone();
    with_value.value = Some(2.0);
    let spec = prepare_variable_set(&with_value, &reg()).unwrap();
    assert_eq!(spec.change, Change::Value { value: 2.0, units: ValueUnits::Inch });
    let mut clear = args();
    clear.clear_limit = Some(true);
    assert_eq!(prepare_variable_set(&clear, &reg()).unwrap().limit, Some(LimitAsk::Clear));
    let mut not_clear = args();
    not_clear.clear_limit = Some(false);
    let err = prepare_variable_set(&not_clear, &reg()).unwrap_err();
    assert!(err.contains("Give `formula`"), "{err}");
}

#[test]
fn refused_limit_arguments_say_why() {
    let mut no_units = args();
    no_units.allowed = Some(vec![1.0, 2.0]);
    let mut outside = args();
    (outside.min, outside.max) = (Some(3.0), Some(4.0));
    (outside.value, outside.units) = (Some(2.0), Some(ValueUnitsArg::In));
    let mut clear = args();
    (clear.clear_limit, clear.units) = (Some(true), Some(ValueUnitsArg::In));
    let mut both = outside.clone();
    both.allowed = Some(vec![2.0]);
    let cases = [
        (no_units, "need `units`"),
        (outside, "the range 3 in to 4 in (both allowed), does not hold the value 2 in"),
        (clear, "`units` goes with `formula` or `value`, or with `min`"),
        (both, "Give one limit"),
    ];
    for (a, expected) in cases {
        let err = prepare_variable_set(&a, &reg()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn the_dry_run_says_what_would_be_set_or_removed() {
    let value = Change::Value { value: 2.0, units: ValueUnits::Inch };
    let text = set_summary(&spec(value, put(one_to_three())));
    for part in [
        "Width in doc-1 would get the value 2 in",
        " A value outside the present limit of the entry is refused first.",
        " Then the range 1 in to 3 in (both allowed) would be set as its limit",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let text = set_summary(&spec(Change::Keep, Some(LimitAsk::Clear)));
    assert!(text.starts_with("Width in doc-1 would keep its value and formula"), "{text}");
    assert!(text.ends_with(" Its limit, a range or a list, would be removed."), "{text}");
    let formula = set_summary(&spec(Change::Formula("Height".to_owned()), None));
    assert!(!formula.contains("limit"), "{formula}");
}

#[test]
fn refusals_name_the_limit_and_change_nothing() {
    let value = Change::Value { value: 4.0, units: ValueUnits::Inch };
    let cases = [
        (
            spec(value, None),
            LimitBlock::Outside { value: 4.0 * IN, limit: one_to_three() },
            "Refused: 4 in is outside the limit of Width, the range 1 in to 3 in (both allowed), \
             and Solid Edge would keep the old value with no error. Give a value inside it, a \
             new limit with the value (`min`, `max`, `allowed`), or `clear_limit: true` to \
             remove the limit. Nothing was sent to Solid Edge and nothing changed.\n",
        ),
        (
            spec(Change::Keep, put(Limit::Allowed(vec![IN, 3.0 * IN]))),
            LimitBlock::WouldNotHold { value: 2.0 * IN },
            "Refused: the values 1 in, 3 in does not hold the value of Width, 2 in, and Solid \
             Edge would take the list and leave the value outside it.",
        ),
        (
            spec(Change::Keep, Some(LimitAsk::Clear)),
            LimitBlock::Unreadable,
            "Refused: Width does not answer what limit it has, so no limit is put on it; limits \
             are for variables, and a named dimension has none.",
        ),
    ];
    for (spec, block, expected) in cases {
        let text = set_text(&spec, &done(Err(VariableRefusal::Limit(block)))).unwrap_err();
        assert!(text.starts_with(expected), "{expected}\n{text}");
    }
    let alone = spec(Change::Keep, Some(LimitAsk::Clear));
    let text = set_text(&alone, &done(Err(VariableRefusal::NotThere))).unwrap_err();
    assert!(text.starts_with("Refused: doc-1 has no variable Width, and a limit"), "{text}");
}

#[test]
fn the_limit_read_back_is_one_line_and_a_change_without_one_says_nothing() {
    let value = Change::Value { value: 2.0, units: ValueUnits::Inch };
    let asked = spec(value.clone(), put(one_to_three()));
    let after = LimitState::Limited(one_to_three());
    let text = answer(&asked, 2.0 * IN, limit_done(true, after.clone())).unwrap();
    assert!(text.ends_with("Limit: 1 in to 3 in (both allowed).\n"), "{text}");
    // A value set on an entry that has a limit: the limit is said too.
    let plain = spec(value, None);
    let text = answer(&plain, 2.0 * IN, limit_done(false, after)).unwrap();
    assert!(text.ends_with("Limit: 1 in to 3 in (both allowed).\n"), "{text}");
    let list = LimitState::Limited(Limit::Allowed(vec![IN, 2.0 * IN]));
    let text = answer(&plain, 2.0 * IN, limit_done(false, list)).unwrap();
    assert!(text.ends_with("Allowed values: 1 in, 2 in.\n"), "{text}");
    for after in [LimitState::NoLimit, LimitState::Unread] {
        let text = answer(&plain, 2.0 * IN, limit_done(false, after)).unwrap();
        assert!(!text.contains("Limit") && !text.contains("limit"), "{text}");
    }
    let cleared = spec(Change::Keep, Some(LimitAsk::Clear));
    let text = answer(&cleared, 2.0 * IN, limit_done(true, LimitState::NoLimit)).unwrap();
    assert!(text.ends_with("Limit removed.\n"), "{text}");
}

#[test]
fn a_limit_that_did_not_come_out_is_an_error_that_says_what_solid_edge_holds() {
    let value = Change::Value { value: 2.0, units: ValueUnits::Inch };
    let asked = spec(value, put(one_to_three()));
    let end = |value| End { value, exclusive: false };
    let widened = LimitState::Limited(Limit::Range(Range::Both(end(IN), end(4.0 * IN))));
    let refused = LimitDone {
        put: Some(LimitPut::Sent { refused: Some("Variable.SetValueRangeValues failed".into()) }),
        after: LimitState::NoLimit,
        cleared_first: true,
    };
    let not_sent = LimitDone {
        put: Some(LimitPut::NotSent(LimitBlock::WouldNotHold { value: 5.0 * IN })),
        after: LimitState::NoLimit,
        cleared_first: false,
    };
    let cases = [
        (limit_done(true, widened), "Not as asked: Solid Edge holds the range 1 in to 4 in"),
        (limit_done(true, LimitState::NoLimit), "Not as asked: Solid Edge holds no limit."),
        (limit_done(true, LimitState::Unread), "The limit could not be read back."),
        (Some(refused), "Solid Edge refused the limit: Variable.SetValueRangeValues failed."),
        (Some(not_sent), "The limit was not put: the range 1 in to 3 in (both allowed) does not"),
        (None, "The limit was not reported"),
    ];
    for (limit, expected) in cases {
        let text = answer(&asked, 2.0 * IN, limit).unwrap_err();
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_value_not_taken_and_an_entry_held_back_are_errors() {
    let value = Change::Value { value: 4.0, units: ValueUnits::Inch };
    let text = answer(&spec(value, None), 2.0 * IN, None).unwrap_err();
    assert!(text.contains("Not as asked: Solid Edge holds Width at 2 in, not 4 in;"), "{text}");
    let held = HeldBack {
        name: "TubeOD".to_owned(),
        value: 3.0 * IN,
        refused: 5.0 * IN,
        units: Some(UNITS_DISTANCE),
    };
    let formula = spec(Change::Formula("5 in".to_owned()), None);
    let entry = Some(entry(2.0 * IN));
    let result = SetResult { entry, held: vec![held], ..SetResult::default() };
    let text = set_text(&formula, &done(Ok(result))).unwrap_err();
    let expected = "Held back by its limit: TubeOD keeps 3 in, while its formula gives 5 in, \
                    outside its limit;";
    assert!(text.contains(expected), "{text}");
}
