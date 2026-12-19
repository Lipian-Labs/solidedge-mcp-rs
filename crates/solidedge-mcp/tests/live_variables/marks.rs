// SPDX-License-Identifier: MIT OR Apache-2.0
//! The exposure and comment of `se_variable_set` end to end through rmcp's client, against
//! the stand-in of `live_variables.rs`: the dry run, the refused combinations (nothing is
//! sent), the request as checked data, and the texts of what was put, of a name in use and of
//! a read-back that differs. Every name is invented; expected text is written by hand.

use solidedge_mcp::backend::variable_set::{ExposeBlock, Marks, MarksDone, MarksState};

use super::*;

fn state(exposed: bool, name: &str, comment: &str) -> MarksState {
    MarksState {
        exposed: Some(exposed),
        expose_name: Some(name.to_owned()),
        comment: Some(comment.to_owned()),
    }
}

/// A change whose exposure and comment were put and read back as `after`.
fn put(after: MarksState) -> SetResult {
    let done = MarksDone::Put { before: state(false, "", ""), after, refused: Vec::new() };
    SetResult { marks: Some(done), ..edited() }
}

#[tokio::test]
async fn marks_dry_runs_and_refused_combinations_send_nothing() {
    let backend = seeded();
    let client = connect("marks-dry", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let dry = ok(
        &client,
        "se_variable_set",
        json!({"document": "doc-1", "name": "Width", "expose_name": "Tube OD",
               "comment": "Outer size", "dry_run": true}),
    )
    .await;
    for part in [
        "Dry run: Width in doc-1 would keep its value and formula",
        "`ExposeName` would be put to \"Tube OD\", which exposes it",
        "Its comment would be set to \"Outer size\".",
        "Nothing was sent to Solid Edge and nothing changed.",
    ] {
        assert!(dry.contains(part), "{part}: {dry}");
    }
    let cases = [
        (json!({"document": "doc-1", "name": "Width"}), "or, for a variable that exists"),
        (
            json!({"document": "doc-1", "name": "Width", "expose": false, "expose_name": "OD"}),
            "does not go with `expose: false`",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "expose_name": "   "}),
            "`expose_name` is blank",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "comment": "two\nlines"}),
            "`comment` holds a control character",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "expose": true, "units": "mm"}),
            "`units` goes with `formula` or `value`",
        ),
    ];
    for (args, expected) in cases {
        let text = err(&client, "se_variable_set", args).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn marks_arrive_as_checked_data_and_are_reported_from_the_read_back() {
    let backend = seeded();
    let client = connect("marks-put", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    backend.0.lock().unwrap().outcome = Ok(put(state(true, "Tube OD", "Outer size")));
    let alone = json!({"document": "doc-1", "name": "Width", "expose_name": " Tube OD ",
                       "comment": "Outer size"});
    let text = ok(&client, "se_variable_set", alone).await;
    let start = "Width in doc-1 keeps its value and formula.\nNow: Width = 0.076200000 m";
    assert!(text.starts_with(start), "{text}");
    assert!(text.contains("Exposed as \"Tube OD\".\nComment set to \"Outer size\".\n"), "{text}");
    backend.0.lock().unwrap().outcome = Ok(put(state(false, "Tube OD", "")));
    let with_value = json!({"document": "doc-1", "name": "Width", "value": 3, "units": "in",
                            "expose": false, "comment": ""});
    let text = ok(&client, "se_variable_set", with_value).await;
    for part in [
        "Edited Width in doc-1 with the value 3 in.\n",
        "No longer exposed; its exposed name \"Tube OD\" is kept.\nComment cleared.\n",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["variable_set", "variable_set"]);
        assert_eq!(s.sets[0].change, Change::Keep);
        let named = Marks::new(None, Some("Tube OD"), Some("Outer size")).unwrap();
        assert_eq!(s.sets[0].marks, named);
        assert_eq!(s.sets[1].change, Change::Value { value: 3.0, units: ValueUnits::Inch });
        assert_eq!(s.sets[1].marks, Marks::new(Some(false), None, Some("")).unwrap());
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_name_in_use_a_differing_read_back_and_a_missing_name_are_error_results() {
    let backend = seeded();
    let client = connect("marks-err", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let args = json!({"document": "doc-1", "name": "Width", "expose_name": "Tube OD"});
    let taken = ExposeBlock::Taken { name: "Tube OD".to_owned(), by: "TubeOD".to_owned() };
    let unchecked = ExposeBlock::Unchecked { read: 1000, total: Some(1200) };
    let cases = [
        (
            Err(VariableRefusal::Exposure(taken)),
            "Refused: \"Tube OD\" is already the exposed name of TubeOD, and Solid Edge takes an \
             exposed name once. Give another `expose_name`. Nothing was sent to Solid Edge and \
             nothing changed.",
        ),
        (
            Err(VariableRefusal::Exposure(unchecked)),
            "Refused: 1000 of the 1200 entries of the variable table answered whether they are \
             exposed",
        ),
        (
            Err(VariableRefusal::Exposure(ExposeBlock::OwnNameUnread)),
            "Refused: the exposed name Width has now could not be read",
        ),
        (
            Ok(put(state(true, "Tube", ""))),
            "Not as asked: Solid Edge exposes it as \"Tube\", not as \"Tube OD\".",
        ),
        (Ok(edited()), "The exposure and the comment were not reported."),
        (Err(VariableRefusal::NotThere), "Refused: doc-1 has no variable or named dimension Width"),
    ];
    for (outcome, expected) in cases {
        backend.0.lock().unwrap().outcome = outcome;
        let text = err(&client, "se_variable_set", args.clone()).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    client.cancel().await.unwrap();
}
