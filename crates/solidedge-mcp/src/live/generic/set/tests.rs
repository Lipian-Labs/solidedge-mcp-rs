// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_set`'s arguments and answer text, with hand-written expected text. Every name is
//! invented.

use serde_json::json;

use super::*;
use crate::backend::generic::{GenericTarget, HandleText, ObjectType};

fn handle(text: &str) -> HandleText {
    HandleText::parse(text).unwrap()
}

fn asked(value: GenericArg) -> SetRequest {
    let target = GenericTarget::Handle(handle("obj-1-1-1-1"));
    SetRequest { target, member: "Ratio".to_owned(), value, dry_run: false }
}

fn answer(before: Reading, now: Option<Reading>) -> SetAnswer {
    let target_type = ObjectType { name: "Gear".to_owned(), library: "DemoLib".to_owned() };
    SetAnswer { target_type, before, now }
}

fn number(n: f64) -> Reading {
    Reading::Value(GenericValue::Number(n))
}

fn spoke() -> Reading {
    Reading::Object(Some(ObjectType { name: "Spoke".to_owned(), library: "DemoLib".to_owned() }))
}

#[test]
fn the_arguments_are_checked_for_their_form() {
    let args = |value| SetArgs {
        target: "application".to_owned(),
        member: "Visible".to_owned(),
        value,
        dry_run: Some(true),
        alerts: None,
    };
    assert_eq!(
        request(&args(json!(true))),
        Ok(SetRequest {
            target: GenericTarget::Application,
            member: "Visible".to_owned(),
            value: GenericArg::Scalar(Scalar::Bool(true)),
            dry_run: true,
        })
    );
    let held = request(&args(json!({"handle": "obj-1-1-2-1"}))).map(|r| r.value);
    assert_eq!(held, Ok(GenericArg::Handle(handle("obj-1-1-2-1"))));
    assert_eq!(request(&args(json!(null))).map(|r| r.value), Ok(GenericArg::Null));
    assert_eq!(
        request(&args(json!({"name": "x"}))),
        Err("`value` is an object that is not {\"handle\": \"obj-...\"}, {\"missing\": true} or \
             {\"out\": true}; no other object is taken."
            .to_owned())
    );
    let mut bad = args(json!(1));
    bad.member = "Visible.Value".to_owned();
    assert!(request(&bad).unwrap_err().starts_with("`member` must be one member name"));
}

#[test]
fn a_value_that_took_is_set() {
    let sent = GenericArg::Scalar(Scalar::Int(3));
    let text = answer_text(&asked(sent), &answer(number(2.0), Some(number(3.0))));
    assert_eq!(
        text,
        Ok("Gear.Ratio (library DemoLib) on object obj-1-1-1-1: set.\n\
            - before: number 2\n\
            - sent: integer 3\n\
            - now: number 3\n"
            .to_owned())
    );
}

#[test]
fn a_value_that_did_not_take_is_an_error() {
    let sent = GenericArg::Scalar(Scalar::Int(99));
    let zero = Reading::Value(GenericValue::Int(0));
    let text = answer_text(&asked(sent), &answer(zero.clone(), Some(zero)));
    assert_eq!(
        text,
        Err(
            "Gear.Ratio (library DemoLib) on object obj-1-1-1-1: not set. Solid Edge accepted the \
             call but the property reads back as integer 0.\n\
             - before: integer 0\n\
             - sent: integer 99\n\
             - now: integer 0\n"
                .to_owned()
        )
    );
}

#[test]
fn an_object_is_shown_by_its_type_and_not_compared() {
    let sent = GenericArg::Handle(handle("obj-1-1-4-1"));
    let text = answer_text(&asked(sent), &answer(spoke(), Some(spoke())));
    assert_eq!(
        text,
        Ok("Gear.Ratio (library DemoLib) on object obj-1-1-1-1: set; an object was sent, so the \
            object read back is not compared.\n\
            - before: an object of type Spoke (library DemoLib)\n\
            - sent: object obj-1-1-4-1\n\
            - now: an object of type Spoke (library DemoLib)\n"
            .to_owned())
    );
}

#[test]
fn reads_that_failed_or_cannot_be_made_say_so() {
    let sent = GenericArg::Scalar(Scalar::Text("Spur".to_owned()));
    let failed = Reading::Failed("it raised an exception".to_owned());
    let text = answer_text(&asked(sent.clone()), &answer(failed.clone(), Some(failed)));
    assert_eq!(
        text,
        Ok("Gear.Ratio (library DemoLib) on object obj-1-1-1-1: set, but reading it back \
            failed, so the value was not checked.\n\
            - before: could not be read (it raised an exception)\n\
            - sent: text \"Spur\"\n\
            - now: could not be read (it raised an exception)\n"
            .to_owned())
    );
    let blind = answer(Reading::NotReadable, Some(Reading::NotReadable));
    let text = answer_text(&asked(sent), &blind).unwrap();
    assert!(
        text.starts_with(
            "Gear.Ratio (library DemoLib) on object obj-1-1-1-1: set; the property cannot be \
             read, so the value was not checked.\n- before: cannot be read (the property has no \
             get accessor)\n"
        ),
        "{text}"
    );
}

#[test]
fn a_dry_run_says_what_would_be_sent() {
    let dry = SetRequest { dry_run: true, ..asked(GenericArg::Null) };
    let text = answer_text(&dry, &answer(spoke(), None));
    assert_eq!(
        text,
        Ok("Dry run: Gear.Ratio (library DemoLib) on object obj-1-1-1-1: nothing was sent.\n\
            - now: an object of type Spoke (library DemoLib)\n\
            - would send: nothing (no object)\n"
            .to_owned())
    );
}

#[test]
fn a_missing_value_is_not_read_as_null() {
    let missing = json!({"target": "application", "member": "Visible"});
    let err = serde_json::from_value::<SetArgs>(missing).unwrap_err();
    assert!(err.to_string().contains("missing field `value`"), "{err}");
    let null = json!({"target": "application", "member": "Visible", "value": null});
    let args = serde_json::from_value::<SetArgs>(null).unwrap();
    assert_eq!(args.value, serde_json::Value::Null);
}
