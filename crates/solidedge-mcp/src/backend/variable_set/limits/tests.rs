// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit of `se_variable_set` without Solid Edge: which arguments go together, the
//! conversion to database units, the condition sent and read back, what a limit holds, and the
//! words. The numbers are invented, except the flags measured.

use super::*;

/// Metres per inch.
const IN: f64 = 0.0254;

fn given() -> LimitGiven {
    LimitGiven::default()
}

fn inches(given: &LimitGiven) -> Result<Option<LimitAsk>, String> {
    LimitAsk::new(given, Some(ValueUnits::Inch))
}

fn end(value: f64, exclusive: bool) -> End {
    End { value, exclusive }
}

/// The limit of a request that must put one.
fn put(given: &LimitGiven) -> Limit {
    match inches(given) {
        Ok(Some(LimitAsk::Put { limit, units: ValueUnits::Inch })) => limit,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_range_is_taken_in_database_units_with_its_ends() {
    let both = LimitGiven { min: Some(1.0), max: Some(3.0), ..given() };
    let both = LimitGiven { max_exclusive: Some(true), ..both };
    assert_eq!(put(&both), Limit::Range(Range::Both(end(IN, false), end(3.0 * IN, true))));
    let low = LimitGiven { min: Some(1.0), min_exclusive: Some(true), ..given() };
    assert_eq!(put(&low), Limit::Range(Range::Low(end(IN, true))));
    let high = LimitGiven { max: Some(2.0), ..given() };
    assert_eq!(put(&high), Limit::Range(Range::High(end(2.0 * IN, false))));
    let angle = LimitGiven { min: Some(10.0), max: Some(20.0), ..given() };
    let Ok(Some(LimitAsk::Put { limit, .. })) = LimitAsk::new(&angle, Some(ValueUnits::Degree))
    else {
        panic!("an angle range is taken")
    };
    assert!(limit.holds(12_f64.to_radians()) && !limit.holds(25_f64.to_radians()));
}

#[test]
fn nothing_asked_is_no_limit_and_clear_is_taken_without_units() {
    assert_eq!(inches(&given()), Ok(None));
    let clear = LimitGiven { clear: true, ..given() };
    assert_eq!(LimitAsk::new(&clear, None), Ok(Some(LimitAsk::Clear)));
}

#[test]
fn refused_limits_say_why() {
    let range = LimitGiven { min: Some(1.0), ..given() };
    let list = LimitGiven { allowed: Some(vec![1.0]), ..given() };
    let too_many = LimitGiven { allowed: Some(vec![1.0; MAX_ALLOWED + 1]), ..given() };
    let cases = [
        (LimitGiven { allowed: Some(vec![1.0]), ..range.clone() }, "Give one limit"),
        (LimitGiven { clear: true, ..range.clone() }, "Give one limit"),
        (LimitGiven { clear: true, ..list }, "Give one limit"),
        (LimitGiven { max_exclusive: Some(false), ..range }, "`max_exclusive` goes with `max`"),
        (LimitGiven { min: Some(3.0), max: Some(1.0), ..given() }, "`min` (3 in) must be below"),
        (LimitGiven { min: Some(2.0), max: Some(2.0), ..given() }, "`min` (2 in) must be below"),
        (LimitGiven { allowed: Some(Vec::new()), ..given() }, "`allowed` is empty"),
        (too_many, "`allowed` holds 65 values; at most 64."),
        (LimitGiven { allowed: Some(vec![1.0, 2.0, 1.0]), ..given() }, "holds 1 in twice"),
        (LimitGiven { min: Some(f64::NAN), ..given() }, "`min` is NaN; give a finite number"),
        (LimitGiven { allowed: Some(vec![1.0, 1e9]), ..given() }, "`allowed` entry 2 is"),
    ];
    for (given, expected) in cases {
        let err = inches(&given).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
    let unitless = LimitGiven { min: Some(1.0), ..given() };
    let err = LimitAsk::new(&unitless, None).unwrap_err();
    assert!(err.contains("need `units`"), "{err}");
}

#[test]
fn the_condition_has_one_flag_per_end() {
    let cases = [
        (Range::Low(end(1.0, true)), ABOVE_LOW),
        (Range::Low(end(1.0, false)), FROM_LOW),
        (Range::High(end(2.0, true)), BELOW_HIGH),
        (Range::High(end(2.0, false)), TO_HIGH),
        (Range::Both(end(1.0, true), end(2.0, true)), 5),
        (Range::Both(end(1.0, false), end(2.0, true)), 6),
        (Range::Both(end(1.0, true), end(2.0, false)), 9),
        (Range::Both(end(1.0, false), end(2.0, false)), 10),
    ];
    for (range, condition) in cases {
        assert_eq!(range.condition(), condition, "{range:?}");
        assert_eq!(Range::from_values(1.0, condition, 2.0), Some(range));
    }
    // The unused end is sent as 0.
    assert_eq!(Range::High(end(2.0, false)).values(), (0.0, TO_HIGH, 2.0));
}

#[test]
fn a_range_read_back_lets_the_allowing_flag_win_and_holds_no_list() {
    let both = Range::from_values(1.0, FROM_LOW | ABOVE_LOW, 2.0);
    assert_eq!(both, Some(Range::Low(end(1.0, false))));
    let high = Range::from_values(1.0, TO_HIGH | BELOW_HIGH, 2.0);
    assert_eq!(high, Some(Range::High(end(2.0, false))));
    assert_eq!(Range::from_values(0.0, 0, 0.0), None);
    assert_eq!(Range::from_values(-2_147_483_648.0, LIST_CONDITION, 2_147_483_647.0), None);
}

#[test]
fn a_limit_holds_what_it_allows_ends_and_list_within_the_tolerance() {
    let range = Limit::Range(Range::Both(end(1.0, false), end(3.0, true)));
    let cases = [(1.0, true), (1.0 - VALUE_TOLERANCE / 2.0, true), (2.0, true), (3.0, false)];
    for (value, holds) in cases {
        assert_eq!(range.holds(value), holds, "{value}");
    }
    assert!(!range.holds(0.5) && !range.holds(3.5));
    let above = Limit::Range(Range::Low(end(1.0, true)));
    assert!(!above.holds(1.0) && above.holds(100.0));
    let list = Limit::Allowed(vec![1.0, 2.0]);
    assert!(list.holds(2.0 + VALUE_TOLERANCE / 2.0) && !list.holds(1.5));
}

#[test]
fn limits_compare_within_the_tolerance_and_a_list_in_any_order() {
    let a = Limit::Allowed(vec![1.0, 2.0]);
    assert!(a.same(&Limit::Allowed(vec![2.0, 1.0 + VALUE_TOLERANCE / 2.0])));
    assert!(!a.same(&Limit::Allowed(vec![1.0])));
    let range = Limit::Range(Range::Both(end(1.0, false), end(3.0, false)));
    let widened = Limit::Range(Range::Both(end(1.0, false), end(4.0, false)));
    let open = Limit::Range(Range::Both(end(1.0, true), end(3.0, false)));
    assert!(range.same(&range) && !range.same(&widened) && !range.same(&open));
    assert!(!range.same(&a));
}

#[test]
fn a_limit_must_hold_the_value_the_request_sets() {
    let range = put(&LimitGiven { min: Some(3.0), max: Some(4.0), ..given() });
    let ask = LimitAsk::Put { limit: range, units: ValueUnits::Inch };
    let value = |value| Change::Value { value, units: ValueUnits::Inch };
    assert_eq!(ask.holds_change(&value(3.5)), Ok(()));
    let err = ask.holds_change(&value(2.0)).unwrap_err();
    let expected = "The limit asked, the range 3 in to 4 in (both allowed), does not hold the \
                    value 2 in; Solid Edge would take the range and silently widen it to hold \
                    the value.";
    assert!(err.starts_with(expected), "{err}");
    assert_eq!(ask.holds_change(&Change::Formula("Width".to_owned())), Ok(()));
    let list = LimitAsk::Put { limit: Limit::Allowed(vec![IN]), units: ValueUnits::Inch };
    let err = list.holds_change(&value(2.0)).unwrap_err();
    assert!(err.contains("the values 1 in, does not hold"), "{err}");
    assert!(err.contains("leave the value outside it"), "{err}");
    assert_eq!(LimitAsk::Clear.holds_change(&value(2.0)), Ok(()));
}

#[test]
fn ranges_are_said_in_words() {
    let units = ValueUnits::Inch;
    let cases = [
        (Range::Low(end(IN, true)), "more than 1 in"),
        (Range::Low(end(IN, false)), "at least 1 in"),
        (Range::High(end(3.0 * IN, true)), "less than 3 in"),
        (Range::High(end(3.0 * IN, false)), "at most 3 in"),
        (Range::Both(end(IN, false), end(3.0 * IN, false)), "1 in to 3 in (both allowed)"),
        (Range::Both(end(IN, true), end(3.0 * IN, true)), "1 in to 3 in (neither end allowed)"),
        (
            Range::Both(end(IN, false), end(3.0 * IN, true)),
            "1 in to 3 in (1 in allowed, 3 in not)",
        ),
        (
            Range::Both(end(IN, true), end(3.0 * IN, false)),
            "1 in to 3 in (1 in not allowed, 3 in allowed)",
        ),
    ];
    for (range, expected) in cases {
        assert_eq!(range.words(units), expected);
    }
    let list = Limit::Allowed(vec![IN, 0.0508]);
    assert_eq!(list.words(units), "the values 1 in, 2 in");
}

#[test]
fn numbers_are_shown_in_the_unit_asked_or_that_of_the_entry() {
    assert_eq!(shown(ValueUnits::Millimetre, 0.0254), "25.4 mm");
    assert_eq!(shown(ValueUnits::Degree, 10_f64.to_radians()), "10 deg");
    assert_eq!(shown(ValueUnits::Scalar, 4.0), "4");
    assert!((database(ValueUnits::Millimetre, 25.4) - 0.0254).abs() < 1e-12);
    let cases = [
        ((Some(ValueUnits::Millimetre), Some(UNITS_DISTANCE)), ValueUnits::Millimetre),
        ((Some(ValueUnits::Millimetre), Some(UNITS_ANGLE)), ValueUnits::Degree),
        ((None, Some(UNITS_DISTANCE)), ValueUnits::Inch),
        ((None, None), ValueUnits::Scalar),
        ((Some(ValueUnits::Scalar), None), ValueUnits::Scalar),
    ];
    for ((asked, units), expected) in cases {
        assert_eq!(shown_units(asked, units), expected, "{asked:?} {units:?}");
    }
}
