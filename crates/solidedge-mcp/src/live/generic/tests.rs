// SPDX-License-Identifier: MIT OR Apache-2.0
//! The generic tools' argument parsing and answer text, with hand-written expected text.

use serde_json::json;

use super::args::{arguments, member, release, target};
use super::*;
use crate::backend::generic::{
    CallKind, GenericArg, GenericTarget, HandleText, MAX_ARG_ARRAY_ITEMS, MAX_ARG_TEXT_CHARS,
    ObjectType, Scalar,
};

fn handle(text: &str) -> HandleText {
    HandleText::parse(text).unwrap()
}

fn parse(value: serde_json::Value) -> Result<Vec<GenericArg>, String> {
    let serde_json::Value::Array(values) = value else { panic!("not an array") };
    arguments(&values)
}

#[test]
fn targets_are_two_words_or_a_handle() {
    assert_eq!(target("application"), Ok(GenericTarget::Application));
    assert_eq!(target(" active_document "), Ok(GenericTarget::ActiveDocument));
    assert_eq!(target("obj-1-1-2-1"), Ok(GenericTarget::Handle(handle("obj-1-1-2-1"))));
    assert_eq!(
        target("Application.Documents"),
        Err("`target` must be \"application\", \"active_document\" or a handle such as \
             obj-1-1-2-1 that se_get or se_call returned; \"Application.Documents\" is none of \
             them."
            .to_owned())
    );
}

#[test]
fn member_names_follow_the_automation_rule() {
    assert_eq!(member(" Name "), Ok("Name".to_owned()));
    assert_eq!(member("_NewEnum"), Ok("_NewEnum".to_owned()));
    for bad in ["", "1st", "Documents.Item", "Item(1)", "a b", &"a".repeat(129)] {
        assert!(member(bad).is_err(), "{bad:?}");
    }
    assert_eq!(
        member("Item(1)"),
        Err("`member` must be one member name: 1 to 128 ASCII letters, digits and _, not \
             starting with a digit (no dots, spaces or brackets); \"Item(1)\" is not."
            .to_owned())
    );
}

#[test]
fn every_argument_shape_is_parsed() {
    let parsed = parse(json!([
        true,
        5,
        0.25,
        "text",
        {"handle": "obj-1-1-2-1"},
        {"missing": true},
        null,
        [1, 2.5, "x", false],
        {"out": true}
    ]));
    assert_eq!(
        parsed,
        Ok(vec![
            GenericArg::Scalar(Scalar::Bool(true)),
            GenericArg::Scalar(Scalar::Int(5)),
            GenericArg::Scalar(Scalar::Number(0.25)),
            GenericArg::Scalar(Scalar::Text("text".to_owned())),
            GenericArg::Handle(handle("obj-1-1-2-1")),
            GenericArg::Missing,
            GenericArg::Null,
            GenericArg::Array(vec![
                Scalar::Int(1),
                Scalar::Number(2.5),
                Scalar::Text("x".to_owned()),
                Scalar::Bool(false),
            ]),
            GenericArg::Out,
        ])
    );
}

#[test]
fn other_argument_shapes_are_refused_with_a_sentence() {
    let long = "x".repeat(MAX_ARG_TEXT_CHARS + 1);
    let cases = [
        (
            json!([{"handle": "doc-1"}]),
            "Argument 1: \"doc-1\" is not a handle; give one that se_get or se_call returned, \
             such as obj-1-1-2-1.",
        ),
        (
            json!([1, {"missing": false}]),
            "Argument 2 is an object that is not {\"handle\": \"obj-...\"}, {\"missing\": \
             true} or {\"out\": true}; no other object is taken.",
        ),
        (
            json!([{"handle": "obj-1-1-2-1", "missing": true}]),
            "Argument 1 is an object that is not {\"handle\": \"obj-...\"}, {\"missing\": \
             true} or {\"out\": true}; no other object is taken.",
        ),
        (
            json!([{"out": false}]),
            "Argument 1 is an object that is not {\"handle\": \"obj-...\"}, {\"missing\": \
             true} or {\"out\": true}; no other object is taken.",
        ),
        (
            json!([[[1]]]),
            "Argument 1 is an array holding something other than booleans, numbers and \
             strings; an array takes only plain values, or only object handles ({\"handle\": \
             \"obj-...\"}). Arrays of arrays and null items are not taken.",
        ),
        (
            json!([[1, null]]),
            "Argument 1 is an array holding something other than booleans, numbers and \
             strings; an array takes only plain values, or only object handles ({\"handle\": \
             \"obj-...\"}). Arrays of arrays and null items are not taken.",
        ),
        (
            json!([1, [{"handle": "obj-1-1-2-1"}, 2]]),
            "Argument 2 is an array mixing object handles with other items; an array of \
             objects takes only object handles ({\"handle\": \"obj-...\"}), with no null \
             items.",
        ),
        (
            json!([[null, {"handle": "obj-1-1-2-1"}]]),
            "Argument 1 is an array mixing object handles with other items; an array of \
             objects takes only object handles ({\"handle\": \"obj-...\"}), with no null \
             items.",
        ),
        (
            json!([[{"handle": "obj-1-1-2-1"}, {"missing": true}]]),
            "Argument 1 is an array mixing object handles with other items; an array of \
             objects takes only object handles ({\"handle\": \"obj-...\"}), with no null \
             items.",
        ),
        (
            json!([[{"handle": "obj-1-1-2-1"}, {"handle": "doc-1"}]]),
            "Argument 1: \"doc-1\" is not a handle; give one that se_get or se_call returned, \
             such as obj-1-1-2-1.",
        ),
        (json!([long]), "Argument 1 is a string of 4097 characters; at most 4096 are taken."),
    ];
    for (value, expected) in cases {
        assert_eq!(parse(value), Err(expected.to_owned()));
    }
    let many = serde_json::Value::Array(vec![json!(1); 33]);
    assert_eq!(parse(many), Err("33 arguments given; at most 32 are passed.".to_owned()));
}

#[test]
fn an_array_of_handles_is_an_array_of_objects() {
    let parsed = parse(json!([
        [{"handle": "obj-1-1-2-1"}, {"handle": " obj-1-1-3-1 "}],
        [{"handle": "obj-1-1-2-1"}],
        []
    ]));
    assert_eq!(
        parsed,
        Ok(vec![
            GenericArg::ObjectArray(vec![handle("obj-1-1-2-1"), handle("obj-1-1-3-1")]),
            GenericArg::ObjectArray(vec![handle("obj-1-1-2-1")]),
            // An empty array says nothing of its items: the check decides what it fits.
            GenericArg::Array(Vec::new()),
        ])
    );
    let many: Vec<serde_json::Value> =
        vec![json!({"handle": "obj-1-1-2-1"}); MAX_ARG_ARRAY_ITEMS + 1];
    assert_eq!(
        parse(json!([many])),
        Err("Argument 1 is an array of 1025 items; at most 1024 are taken.".to_owned())
    );
}

#[test]
fn release_takes_handles_or_all() {
    let args = |handles: Option<Vec<&str>>, all: Option<bool>| ReleaseArgs {
        handles: handles.map(|h| h.into_iter().map(str::to_owned).collect()),
        all,
    };
    assert_eq!(release(&args(None, Some(true))), Ok(ReleaseRequest::All));
    assert_eq!(
        release(&args(Some(vec!["obj-1-1-2-1", "obj-1-1-2-1", "obj-1-1-3-1"]), None)),
        Ok(ReleaseRequest::Handles(vec![handle("obj-1-1-2-1"), handle("obj-1-1-3-1")]))
    );
    assert_eq!(
        release(&args(Some(vec!["obj-1-1-2-1"]), Some(true))),
        Err("Give `handles` or `all: true`, not both.".to_owned())
    );
    assert_eq!(
        release(&args(None, Some(false))),
        Err("Give `handles` (the handles to give back) or `all: true` (every kept handle)."
            .to_owned())
    );
    assert_eq!(
        release(&args(Some(Vec::new()), None)),
        Err("`handles` holds 0 handles; give 1 to 64, or `all: true`.".to_owned())
    );
    assert_eq!(
        release(&args(Some(vec!["sketch-1"]), None)),
        Err("\"sketch-1\" in `handles` is not a handle; give ones se_get or se_call returned, \
             such as obj-1-1-2-1."
            .to_owned())
    );
}

fn answer_with(value: GenericValue, outputs: Vec<GenericOutput>, kept: usize) -> String {
    let request = GenericRequest {
        kind: CallKind::Get,
        target: GenericTarget::Application,
        member: "Documents".to_owned(),
        args: Vec::new(),
    };
    let target_type = ObjectType { name: "Application".to_owned(), library: "DemoLib".to_owned() };
    answer_text(&request, &GenericAnswer { target_type, value, outputs, kept })
}

fn answer_for(value: GenericValue, kept: usize) -> String {
    answer_with(value, Vec::new(), kept)
}

#[test]
fn scalars_are_shown_with_their_kind() {
    let cases = [
        (GenericValue::Empty, "empty (no value)"),
        (GenericValue::Null, "null"),
        (GenericValue::Nothing, "nothing (no object)"),
        (GenericValue::Bool(true), "boolean true"),
        (GenericValue::Int(-3), "integer -3"),
        (GenericValue::Number(0.0254), "number 0.0254"),
        (GenericValue::Text("Say \"hi\"\n".to_owned()), "text \"Say \\\"hi\\\"\\u{a}\""),
        (GenericValue::Date(46_024.5), "date 2026-01-02T12:00:00"),
        (GenericValue::Currency("12.3400".to_owned()), "currency 12.3400"),
        (GenericValue::Decimal("-1.050".to_owned()), "decimal -1.050"),
        (GenericValue::ErrorCode(0x8002_0004_u32 as i32), "error code 0x80020004"),
    ];
    for (value, line) in cases {
        assert_eq!(
            answer_for(value, 0),
            format!("Application.Documents (library DemoLib) on the application:\n{line}\n")
        );
    }
}

#[test]
fn objects_are_kept_and_say_how_to_use_them() {
    let documents = GenericValue::Object(KeptObject {
        handle: handle("obj-1-1-2-1"),
        object_type: Some(ObjectType {
            name: "Documents".to_owned(),
            library: "DemoLib".to_owned(),
        }),
    });
    let bare =
        GenericValue::Object(KeptObject { handle: handle("obj-1-1-3-1"), object_type: None });
    assert_eq!(
        answer_for(GenericValue::Array(vec![documents, bare, GenericValue::Int(7)]), 2),
        "Application.Documents (library DemoLib) on the application:\n\
         array of 3 item(s)\n\
         - 1: object obj-1-1-2-1, type Documents (library DemoLib)\n\
         - 2: object obj-1-1-3-1, type unknown (it offers no type information)\n\
         - 3: integer 7\n\
         Kept: 2 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n"
    );
}

#[test]
fn release_says_what_was_given_back() {
    assert_eq!(
        release_text(&ReleaseRequest::All, 0, 0),
        "No handles were kept; nothing to give back.\n"
    );
    assert_eq!(release_text(&ReleaseRequest::All, 3, 0), "Gave back 3 handles; 0 still kept.\n");
    let one = ReleaseRequest::Handles(vec![handle("obj-1-1-2-1")]);
    assert_eq!(release_text(&one, 1, 4), "Gave back 1 handle; 4 still kept.\n");
}

fn output(position: usize, name: &str, value: GenericValue) -> GenericOutput {
    GenericOutput { position, name: name.to_owned(), value }
}

#[test]
fn outputs_follow_the_value_by_parameter_name() {
    let low = GenericValue::Array(vec![GenericValue::Number(-0.01); 3]);
    let face =
        GenericValue::Object(KeptObject { handle: handle("obj-1-1-4-1"), object_type: None });
    let outputs = vec![
        output(0, "Low", GenericValue::Number(0.0)),
        output(1, "High", GenericValue::Number(0.03)),
        output(2, "LowPoint", low),
        output(3, "", face),
    ];
    assert_eq!(
        answer_with(GenericValue::Empty, outputs, 1),
        "Application.Documents (library DemoLib) on the application:\n\
         empty (no value)\n\
         Outputs:\n\
         - Low = number 0\n\
         - High = number 0.03\n\
         - LowPoint = array of 3 item(s)\n  \
         - 1: number -0.01\n  \
         - 2: number -0.01\n  \
         - 3: number -0.01\n\
         - argument 4 = object obj-1-1-4-1, type unknown (it offers no type information)\n\
         Kept: 1 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n"
    );
}

#[test]
fn long_output_arrays_are_cut_with_the_full_count() {
    let many = GenericValue::Array(vec![GenericValue::Int(1); MAX_SHOWN_ITEMS.saturating_add(2)]);
    let text = answer_with(GenericValue::Int(2), vec![output(0, "Values", many)], 0);
    let start = "Outputs:\n- Values = array of 502 item(s)\n  - 1: integer 1\n";
    assert!(text.contains(start), "{text}");
    assert!(text.ends_with("  - 500: integer 1\n  ... and 2 more item(s), not shown.\n"), "{text}");
}
