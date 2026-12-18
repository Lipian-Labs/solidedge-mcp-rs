// SPDX-License-Identifier: MIT OR Apache-2.0
//! The line format and the arguments in short.

use serde_json::json;

use super::*;

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

fn start_line(args: &Value) -> Line<'_> {
    Line {
        ts: "2026-01-15T09:30:00Z".to_owned(),
        phase: Phase::Start,
        id: 7,
        pid: 4242,
        tool: "se_extrude",
        mode: "full",
        args,
        outcome: None,
        ms: None,
        text: None,
    }
}

#[test]
fn a_start_line_has_its_fields_in_order_and_one_newline() {
    let args = json!({"document": "doc-1", "distance": 10});
    let bytes = encode(&start_line(&args)).unwrap();
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "{\"ts\":\"2026-01-15T09:30:00Z\",\"phase\":\"start\",\"id\":7,\"pid\":4242,\
         \"tool\":\"se_extrude\",\"mode\":\"full\",\"args\":{\"distance\":10,\
         \"document\":\"doc-1\"}}\n"
    );
}

#[test]
fn an_end_line_adds_outcome_duration_and_text() {
    let args = json!({});
    let line = Line {
        phase: Phase::End,
        outcome: Some(Outcome::DryRun),
        ms: Some(12),
        text: Some("Dry run: nothing was sent."),
        ..start_line(&args)
    };
    assert_eq!(
        String::from_utf8(encode(&line).unwrap()).unwrap(),
        "{\"ts\":\"2026-01-15T09:30:00Z\",\"phase\":\"end\",\"id\":7,\"pid\":4242,\
         \"tool\":\"se_extrude\",\"mode\":\"full\",\"args\":{},\"outcome\":\"dry_run\",\"ms\":12,\
         \"text\":\"Dry run: nothing was sent.\"}\n"
    );
}

#[test]
fn outcomes_are_written_in_snake_case() {
    let names: Vec<String> = [Outcome::Done, Outcome::DryRun, Outcome::Refused, Outcome::Error]
        .iter()
        .map(|o| serde_json::to_string(o).unwrap())
        .collect();
    assert_eq!(names, ["\"done\"", "\"dry_run\"", "\"refused\"", "\"error\""]);
}

#[test]
fn control_characters_cannot_start_a_new_line() {
    let args = short_args(&object(json!({"document": "doc-1\n{\"phase\":\"end\"}\r\u{1b}\u{0}"})));
    let bytes = encode(&start_line(&args)).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text.matches('\n').count(), 1, "{text}");
    assert!(text.ends_with('\n'));
    assert!(!text.contains('\r'), "{text}");
    assert!(text.contains(r#"doc-1\n{\"phase\":\"end\"}\r\u001b\u0000"#), "{text}");
    let back: Value = serde_json::from_str(text.trim_end()).unwrap();
    assert_eq!(back["args"]["document"], "doc-1\n{\"phase\":\"end\"}\r\u{1b}\u{0}");
}

#[test]
fn long_strings_and_keys_are_cut_with_their_length() {
    assert_eq!(MAX_ARG_CHARS, 200);
    let long = "é".repeat(205);
    let kept = "é".repeat(200);
    let short = short_args(&object(json!({"name": long, long.clone(): 1})));
    let cut_text = format!("{kept}... (205 characters in all)");
    assert_eq!(short["name"], cut_text.as_str());
    assert_eq!(short[cut_text.as_str()], 1);
    let exact = "a".repeat(MAX_ARG_CHARS);
    assert_eq!(short_args(&object(json!({"name": exact.clone()})))["name"], exact.as_str());
}

#[test]
fn long_lists_and_objects_keep_the_first_entries_and_count_the_rest() {
    let items: Vec<u32> = (0..40).collect();
    let short = short_args(&object(json!({"at": items})));
    assert_eq!(MAX_ARG_ITEMS, 32);
    let list = short["at"].as_array().unwrap();
    assert_eq!(list.len(), 33);
    assert_eq!(list[0], 0);
    assert_eq!(list[31], 31);
    assert_eq!(list[32], "... 8 more");

    let wide: Map<String, Value> = (0..35).map(|i| (format!("k{i:02}"), json!(i))).collect();
    let short = short_args(&wide);
    let map = short.as_object().unwrap();
    assert_eq!(map.len(), 33);
    assert_eq!(map["..."], "3 more");
    assert_eq!(map["k00"], 0);
    assert!(!map.contains_key("k34"));
}

#[test]
fn deep_nesting_is_replaced_by_a_note() {
    let deep = json!({"a": [[[[[["seven"]]]]]]});
    let short = short_args(&object(deep));
    // The object is level 0, the outer list level 1, ... the sixth list would be level 6.
    assert_eq!(short["a"][0][0][0][0][0], "(nested deeper than 6 levels)");
    let fits = json!({"a": [[[[["five"]]]]]});
    assert_eq!(short_args(&object(fits))["a"][0][0][0][0][0], "five");
}

#[test]
fn arguments_still_too_big_are_left_out_with_a_note() {
    // Two lists of 32 strings of 200 characters are more than 8192 bytes even in short.
    let many: Vec<String> = (0..40).map(|_| "x".repeat(400)).collect();
    let short = short_args(&object(json!({"elements": many.clone(), "more": many})));
    let note = short.as_str().unwrap();
    assert!(note.starts_with("(left out: "), "{note}");
    assert!(note.ends_with("bytes even in short, over the 8192-byte cap)"), "{note}");
}

#[test]
fn numbers_booleans_and_nulls_are_kept() {
    let args = object(json!({"distance": 12.5, "dry_run": true, "side": null, "plane": 2}));
    assert_eq!(short_args(&args), Value::Object(args));
}

#[test]
fn dry_runs_are_read_from_the_arguments() {
    let args = |value: Value| object(value);
    assert!(is_dry_run("se_extrude", &args(json!({"dry_run": true}))));
    assert!(!is_dry_run("se_extrude", &args(json!({"dry_run": false}))));
    assert!(!is_dry_run("se_extrude", &args(json!({}))));
    assert!(!is_dry_run("se_extrude", &args(json!({"dry_run": "true"}))));
    assert!(is_dry_run(LINKS_REPOINT_TOOL, &args(json!({}))));
    assert!(is_dry_run(LINKS_REPOINT_TOOL, &args(json!({"apply": false}))));
    assert!(!is_dry_run(LINKS_REPOINT_TOOL, &args(json!({"apply": true}))));
    assert!(!is_dry_run(LINKS_REPOINT_TOOL, &args(json!({"apply": true, "dry_run": true}))));
}

#[test]
fn a_tool_without_a_dry_run_is_never_a_dry_run() {
    let asked = object(json!({"dry_run": true}));
    // se_sdk_install ignores the unknown field and installs.
    assert!(!is_dry_run("se_sdk_install", &asked));
    assert!(!is_dry_run("se_call", &asked));
    assert!(!is_dry_run("se_view", &asked));
    for tool in DRY_RUN_TOOLS {
        assert!(is_dry_run(tool, &asked), "{tool}");
    }
}

#[test]
fn an_ending_keeps_the_first_line_of_the_answer_cut() {
    let ending = Ending::new(Outcome::Done, "Created doc-3.\nNext: se_sketch.");
    assert_eq!(ending, Ending { outcome: Outcome::Done, text: "Created doc-3.".to_owned() });
    assert_eq!(Ending::new(Outcome::Error, "").text, "");
    assert_eq!(MAX_TEXT_CHARS, 300);
    let text = Ending::new(Outcome::Done, &"y".repeat(301)).text;
    assert_eq!(text, format!("{}... (301 characters in all)", "y".repeat(300)));
}
