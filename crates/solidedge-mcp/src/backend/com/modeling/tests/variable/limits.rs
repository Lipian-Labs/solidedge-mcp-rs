// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit of `se_variable_set` against the scripted object model: a value outside the
//! present limit and a limit that would not hold the value refused before anything is sent, a
//! range put after the edit and a list or a removal alone, each read back; the old limit
//! removed before a value that replaces it; an entry without limit members (a named dimension)
//! given none; a dependent its limit held back; and that no handle is left. The numbers are
//! invented, except the flags and kinds measured.

use se_com::automation::Value;

use super::super::fake::{Fake, disconnected};
use super::{IN, inches, position, registered, sent, step, table};
use crate::backend::com::modeling::variable_set;
use crate::backend::modeling::{DocId, Registered};
use crate::backend::variable_set::limits::{End, Limit, Range};
use crate::backend::variable_set::{
    Change, HeldBack, LimitAsk, LimitBlock, LimitDone, LimitPut, LimitState, ValueUnits,
    VariableRefusal, VariableSetDone, VariableSetSpec,
};
use crate::backend::ErrorKind;

/// `HasVariableLimit`'s kind for a list.
const KIND_LIST: i64 = 1;
/// And for a range.
const KIND_RANGE: i64 = 2;
/// The condition of a range with both ends allowed.
const BOTH_ALLOWED: i64 = 10;
/// The calls that change a limit.
const LIMIT_CALLS: [&str; 3] =
    ["SetValueRangeValues", "SetValueDiscreteValues", "ClearLimitsOrDiscreteValues"];

/// What `HasVariableLimit` puts in its two outputs.
fn has(limit: bool, kind: i64) -> Value {
    Value::Array(vec![Value::Bool(limit), Value::Int(kind)])
}

/// What `GetValueRangeValues` puts in its three outputs: `low` to `high` inches, both allowed.
fn range_values(low: f64, high: f64) -> Value {
    Value::Array(vec![Value::Float(low * IN), Value::Int(BOTH_ALLOWED), Value::Float(high * IN)])
}

/// What `GetValueDiscreteValues` puts in its output: the values, in inches.
fn list_values(values: &[f64]) -> Value {
    let items = values.iter().map(|v| Value::Float(v * IN)).collect();
    Value::Array(vec![Value::Array(items)])
}

/// `low` to `high` inches, both ends allowed.
fn range(low: f64, high: f64) -> Limit {
    let end = |value: f64| End { value: value * IN, exclusive: false };
    Limit::Range(Range::Both(end(low), end(high)))
}

fn asked(limit: Limit) -> Option<LimitAsk> {
    Some(LimitAsk::Put { limit, units: ValueUnits::Inch })
}

/// The variable table with Width, 2 in, holding the range `low` to `high` inches; the three
/// limit calls answer, and none changes what is read back.
fn limited(low: f64, high: f64) -> Fake {
    let mut f = table();
    f.val("width", "HasVariableLimit", has(true, KIND_RANGE));
    f.val("width", "GetValueRangeValues", range_values(low, high));
    for member in LIMIT_CALLS {
        f.val("width", member, Value::Empty);
    }
    f
}

/// The variable table with Width, 2 in, without a limit.
fn free() -> Fake {
    let mut f = limited(0.0, 0.0);
    f.val("width", "HasVariableLimit", has(false, 0));
    f
}

/// Set `change` and `limit` on `name`, the numbers in inches.
fn run(fake: &Fake, (name, change): (&str, Change), limit: Option<LimitAsk>) -> VariableSetDone {
    let mut registry = registered(fake);
    let spec = VariableSetSpec::new(DocId(1), name, change).unwrap();
    let spec = spec.with_limit(limit).unwrap().with_units(Some(ValueUnits::Inch));
    step(fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap()
}

/// The limit step of a change that went through.
fn limit_of(done: VariableSetDone) -> LimitDone {
    done.outcome.unwrap().limit.unwrap()
}

/// Whether a limit call reached the entry `entry`.
fn limit_sent(fake: &Fake, entry: &str) -> bool {
    let prefixes = LIMIT_CALLS.map(|c| format!("call {entry}.{c}"));
    fake.log().iter().any(|l| prefixes.iter().any(|p| l.starts_with(p.as_str())))
}

#[test]
fn a_range_is_put_after_the_edit_and_read_back() {
    let mut fake = free();
    let on = ("width", "SetValueRangeValues");
    fake.effect(on, ("width", "HasVariableLimit"), has(true, KIND_RANGE));
    fake.effect(on, ("width", "GetValueRangeValues"), range_values(1.0, 4.0));
    let done = run(&fake, ("Width", inches(3.0)), asked(range(1.0, 4.0)));
    let expected = LimitDone {
        put: Some(LimitPut::Sent { refused: None }),
        after: LimitState::Limited(range(1.0, 4.0)),
        cleared_first: false,
    };
    assert_eq!(limit_of(done), expected);
    let log = fake.log();
    let edited = position(&log, "call vars.Edit(Width,3 in)");
    let put = log.iter().position(|l| l.starts_with("call width.SetValueRangeValues(0.0254,10,"));
    assert!(put.is_some_and(|p| p > edited), "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_value_outside_the_present_limit_is_refused_before_it_is_sent() {
    let fake = limited(1.0, 2.5);
    let done = run(&fake, ("Width", inches(3.0)), None);
    let outside = LimitBlock::Outside { value: 3.0 * IN, limit: range(1.0, 2.5) };
    assert_eq!(done.outcome, Err(VariableRefusal::Limit(outside)));
    assert!(!sent(&fake) && !limit_sent(&fake, "width"), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_value_inside_the_present_limit_is_sent_and_the_limit_said() {
    let fake = limited(1.0, 4.0);
    let limit = limit_of(run(&fake, ("Width", inches(3.0)), None));
    assert_eq!((limit.put, limit.after), (None, LimitState::Limited(range(1.0, 4.0))));
    assert!(sent(&fake) && !limit_sent(&fake, "width"), "{:?}", fake.log());
}

#[test]
fn a_list_alone_is_sent_as_an_array_of_doubles_and_read_back() {
    let mut fake = free();
    let on = ("width", "SetValueDiscreteValues");
    fake.effect(on, ("width", "HasVariableLimit"), has(true, KIND_LIST));
    fake.effect(on, ("width", "GetValueDiscreteValues"), list_values(&[1.0, 2.0]));
    let list = Limit::Allowed(vec![IN, 2.0 * IN]);
    let limit = limit_of(run(&fake, ("Width", Change::Keep), asked(list.clone())));
    assert_eq!(limit.after, LimitState::Limited(list));
    assert_eq!(limit.put, Some(LimitPut::Sent { refused: None }));
    let log = fake.log();
    let call = "call width.SetValueDiscreteValues(TypedArray { element: F64";
    assert!(log.iter().any(|l| l.starts_with(call)), "{log:?}");
    assert!(!sent(&fake), "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_limit_alone_that_leaves_out_the_value_is_refused_before_it_is_sent() {
    let cases = [Limit::Allowed(vec![IN, 3.0 * IN]), range(2.5, 4.0)];
    for limit in cases {
        let fake = free();
        let done = run(&fake, ("Width", Change::Keep), asked(limit.clone()));
        let block = LimitBlock::WouldNotHold { value: 2.0 * IN };
        assert_eq!(done.outcome, Err(VariableRefusal::Limit(block)), "{limit:?}");
        assert!(!limit_sent(&fake, "width"), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_removal_alone_is_sent_and_read_back() {
    let mut fake = limited(1.0, 4.0);
    let cleared = ("width", "HasVariableLimit");
    fake.effect(("width", "ClearLimitsOrDiscreteValues"), cleared, has(false, 0));
    let limit = limit_of(run(&fake, ("Width", Change::Keep), Some(LimitAsk::Clear)));
    assert_eq!(limit.after, LimitState::NoLimit);
    position(&fake.log(), "call width.ClearLimitsOrDiscreteValues");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn the_old_limit_is_removed_before_a_value_with_a_new_one() {
    let mut fake = limited(1.0, 2.5);
    let cleared = ("width", "HasVariableLimit");
    fake.effect(("width", "ClearLimitsOrDiscreteValues"), cleared, has(false, 0));
    let limit = limit_of(run(&fake, ("Width", inches(3.0)), Some(LimitAsk::Clear)));
    assert!(limit.cleared_first, "{limit:?}");
    assert_eq!(limit.after, LimitState::NoLimit);
    let log = fake.log();
    let removed = position(&log, "call width.ClearLimitsOrDiscreteValues");
    assert!(removed < position(&log, "call vars.Edit(Width,3 in)"), "{log:?}");
    // Removed once, not again after the edit.
    let removals = log.iter().filter(|l| l.contains("ClearLimitsOrDiscreteValues")).count();
    assert_eq!(removals, 1, "{log:?}");
}

#[test]
fn an_entry_that_does_not_answer_its_limit_gets_none() {
    // TubeOD answers no limit member, as a named dimension does not.
    let fake = table();
    let done = run(&fake, ("TubeOD", Change::Keep), asked(range(1.0, 4.0)));
    assert_eq!(done.outcome, Err(VariableRefusal::Limit(LimitBlock::Unreadable)));
    assert!(!limit_sent(&fake, "tubeod"), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_dependent_its_limit_held_back_is_named() {
    let mut fake = table();
    fake.val("tubeod", "HasVariableLimit", has(true, KIND_LIST));
    fake.val("tubeod", "GetValueOutOfRange", Value::Float(5.0 * IN));
    let result = run(&fake, ("Width", inches(3.0)), None).outcome.unwrap();
    let held = HeldBack {
        name: "TubeOD".to_owned(),
        value: 3.0 * IN,
        refused: 5.0 * IN,
        units: Some(1),
    };
    assert_eq!(result.held, [held]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn an_entry_whose_out_of_range_value_is_its_value_is_not_held() {
    let mut fake = table();
    fake.val("tubeod", "HasVariableLimit", has(true, KIND_RANGE));
    fake.val("tubeod", "GetValueOutOfRange", Value::Float(3.0 * IN));
    let result = run(&fake, ("Width", inches(3.0)), None).outcome.unwrap();
    assert!(result.held.is_empty(), "{:?}", result.held);
}

#[test]
fn a_disconnect_during_the_limit_put_leaves_no_live_handle() {
    let mut fake = free();
    fake.fail("width", "SetValueRangeValues", disconnected);
    let mut registry = registered(&fake);
    let spec = VariableSetSpec::new(DocId(1), "Width", inches(3.0)).unwrap();
    let spec = spec.with_limit(asked(range(1.0, 4.0))).unwrap();
    let err = step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}
