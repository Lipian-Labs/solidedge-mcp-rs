// SPDX-License-Identifier: MIT OR Apache-2.0
//! The guard's decisions, table by table: the argument, a read, the plan, the end check and
//! the sentences.

use serde_json::json;

use super::*;
use crate::alerts::text::{FOUND_OFF, OFF_FOR_CALL, not_restored, not_turned_off};

fn args(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

#[test]
fn the_argument_turns_alerts_off_only_for_off_on_a_tool_that_declares_it() {
    let cases = [
        (json!({}), true, AlertsArg::On),
        (json!({"alerts": null}), true, AlertsArg::On),
        (json!({"alerts": "on"}), true, AlertsArg::On),
        (json!({"alerts": "off"}), true, AlertsArg::Off),
        (json!({"alerts": "off", "dry_run": true}), true, AlertsArg::On),
        (json!({"alerts": "off", "dry_run": false}), true, AlertsArg::Off),
        (json!({"alerts": "off"}), false, AlertsArg::On),
        (json!({"alerts": "maybe"}), false, AlertsArg::On),
    ];
    for (given, declares, expected) in cases {
        assert_eq!(asked(Some(&args(given.clone())), declares), Ok(expected), "{given}");
    }
    assert_eq!(asked(None, true), Ok(AlertsArg::On));
}

#[test]
fn any_other_value_is_refused_with_what_was_sent() {
    let cases = [
        (json!({"alerts": "OFF"}), "\"OFF\""),
        (json!({"alerts": false}), "false"),
        (json!({"alerts": 0}), "0"),
        (json!({"alerts": ["off"]}), "[\"off\"]"),
    ];
    for (given, shown) in cases {
        assert_eq!(
            asked(Some(&args(given)), true),
            Err(format!("`alerts` must be \"on\" or \"off\", not {shown}; nothing was sent."))
        );
    }
}

#[test]
fn a_read_is_on_off_or_unknown() {
    assert_eq!(Seen::of::<()>(&Ok(Some(true))), Seen::On);
    assert_eq!(Seen::of::<()>(&Ok(Some(false))), Seen::Off);
    assert_eq!(Seen::of::<()>(&Ok(None)), Seen::Unknown);
    assert_eq!(Seen::of(&Err(())), Seen::Unknown);
}

#[test]
fn the_plan_restores_what_the_start_check_found_off_and_turns_off_what_was_asked() {
    let cases = [
        (AlertsArg::On, Seen::On, false, false),
        (AlertsArg::On, Seen::Off, true, false),
        (AlertsArg::On, Seen::Unknown, false, false),
        (AlertsArg::Off, Seen::On, false, true),
        (AlertsArg::Off, Seen::Off, true, true),
        (AlertsArg::Off, Seen::Unknown, false, true),
    ];
    for (ask, seen, restore_first, turn_off) in cases {
        let planned = plan(ask, seen, false);
        assert_eq!(planned, Plan { restore_first, turn_off }, "{ask:?} {seen:?}");
    }
}

#[test]
fn an_owed_restore_is_tried_when_the_start_check_could_not_read() {
    for ask in [AlertsArg::On, AlertsArg::Off] {
        assert!(plan(ask, Seen::Unknown, true).restore_first, "{ask:?}");
        assert!(!plan(ask, Seen::On, true).restore_first, "{ask:?}");
        assert!(plan(ask, Seen::Off, true).restore_first, "{ask:?}");
    }
}

#[test]
fn the_end_check_restores_only_what_it_found_off() {
    assert!(restore_at_end(Seen::Off));
    assert!(!restore_at_end(Seen::On));
    assert!(!restore_at_end(Seen::Unknown), "a read that failed changes nothing");
}

#[test]
fn the_answer_gets_one_sentence_per_thing_turned_on() {
    let busy = || Fix::Failed("Solid Edge is busy (invented)".to_owned());
    let not_back = not_restored("Solid Edge is busy (invented)");
    let cases: [(Fix, Fix, bool, Vec<String>); 8] = [
        (Fix::Untouched, Fix::Untouched, false, vec![]),
        (Fix::Restored, Fix::Untouched, false, vec![FOUND_OFF.to_owned()]),
        (Fix::Untouched, Fix::Restored, false, vec![FOUND_OFF.to_owned()]),
        (Fix::Restored, Fix::Restored, false, vec![FOUND_OFF.to_owned()]),
        (Fix::Untouched, busy(), false, vec![not_back.clone()]),
        (Fix::Untouched, Fix::Restored, true, vec![OFF_FOR_CALL.to_owned()]),
        (Fix::Restored, Fix::Restored, true, vec![FOUND_OFF.to_owned(), OFF_FOR_CALL.to_owned()]),
        (busy(), busy(), true, vec![not_back.clone()]),
    ];
    for (start, end, turned_off, expected) in cases {
        assert_eq!(notes(&start, &end, turned_off), expected, "{start:?} {end:?} {turned_off}");
    }
}

#[test]
fn a_refusal_says_why_and_what_the_checks_did() {
    let busy = Fix::Failed("Solid Edge is busy (invented)".to_owned());
    let refused = not_turned_off("Solid Edge still reports them on");
    assert_eq!(
        refusal("Solid Edge still reports them on", &Fix::Untouched, &Fix::Restored),
        std::slice::from_ref(&refused)
    );
    assert_eq!(
        refusal("Solid Edge still reports them on", &Fix::Restored, &busy),
        [refused, FOUND_OFF.to_owned(), not_restored("Solid Edge is busy (invented)")]
    );
}
