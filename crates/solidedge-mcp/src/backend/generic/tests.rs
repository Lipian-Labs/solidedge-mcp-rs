// SPDX-License-Identifier: MIT OR Apache-2.0
//! The handle text's form and the words of the generic data.

use super::*;

#[test]
fn handle_texts_have_the_form_of_a_session_handle() {
    for good in ["obj-1-2-3-4", "obj-0-0-0-0", "obj-4294967295-1-1-1"] {
        let parsed = HandleText::parse(good).map(|h| h.to_string());
        assert_eq!(parsed, Some(good.to_owned()), "{good}");
    }
    let long = format!("obj-{0}-{0}-{0}-{0}", "4294967295");
    assert_eq!(long.len(), MAX_HANDLE_TEXT_BYTES);
    assert!(HandleText::parse(&long).is_some());
    for bad in [
        "",
        "obj-1-2-3",
        "obj-1-2-3-4-5",
        "obj-1-2-+3-4",
        "obj--1-2-3",
        "x-1-2-3-4",
        "OBJ-1-2-3-4",
        "obj-1-2-3-4294967296",
        " obj-1-2-3-4",
    ] {
        assert_eq!(HandleText::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn targets_and_arguments_are_named_in_words() {
    let handle = HandleText::parse("obj-1-1-2-1").unwrap();
    assert_eq!(GenericTarget::Application.to_string(), "the application");
    assert_eq!(GenericTarget::ActiveDocument.to_string(), "the active document");
    assert_eq!(GenericTarget::Handle(handle.clone()).to_string(), "object obj-1-1-2-1");
    let words: Vec<&str> = [
        GenericArg::Scalar(Scalar::Bool(true)),
        GenericArg::Scalar(Scalar::Int(1)),
        GenericArg::Scalar(Scalar::Number(0.5)),
        GenericArg::Scalar(Scalar::Text("a".to_owned())),
        GenericArg::Handle(handle.clone()),
        GenericArg::Missing,
        GenericArg::Null,
        GenericArg::Array(Vec::new()),
        GenericArg::ObjectArray(vec![handle]),
        GenericArg::Out,
    ]
    .iter()
    .map(GenericArg::kind_word)
    .collect();
    assert_eq!(
        words,
        [
            "a boolean",
            "an integer",
            "a number",
            "a string",
            "an object handle",
            "a left-out argument",
            "null",
            "an array",
            "an array of object handles",
            "{\"out\": true}"
        ]
    );
    let object = ObjectType { name: "Application".to_owned(), library: "DemoLib".to_owned() };
    assert_eq!(object.to_string(), "Application (library DemoLib)");
}
