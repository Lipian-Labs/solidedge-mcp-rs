// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_set`'s check, table-driven over invented index entries: each declared type against each
//! kind of value, the members it refuses and their sentences, and whether a value read back is
//! the value sent.

use se_index::db::{Direction, MemberKind, ParamInfo};

use super::*;
use crate::backend::generic::HandleText;
use crate::backend::generic::signature::NamedKind;

/// A member of `Gear` named `Ratio`, of `kind` with `accessors`, declared `type_text`.
fn detail(kind: MemberKind, accessors: &[&str], type_text: &str) -> MemberDetail {
    MemberDetail {
        library: "DemoLib".to_owned(),
        type_name: "Gear".to_owned(),
        declared_in: "Gear".to_owned(),
        name: "Ratio".to_owned(),
        kind,
        access: None,
        accessors: accessors.iter().map(|a| (*a).to_owned()).collect(),
        dispid: Some(1),
        signature: Some("Ratio: double".to_owned()),
        return_type: Some(type_text.to_owned()),
        params: Vec::new(),
        other_help_params: Vec::new(),
        hidden: false,
        restricted: false,
        vararg: false,
        description: None,
        kind_line: None,
        returns: None,
        remarks: None,
        syntax: Vec::new(),
        examples: Vec::new(),
        example_text: None,
        see_also: Vec::new(),
        help_page: None,
        help_only: false,
    }
}

/// A property that can be read and written, declared `type_text`.
fn property(type_text: &str) -> MemberDetail {
    detail(MemberKind::Property, &["get", "put"], type_text)
}

fn at() -> MemberRef {
    MemberRef {
        object: ObjectType { name: "Gear".to_owned(), library: "DemoLib".to_owned() },
        member: "Ratio".to_owned(),
    }
}

fn named() -> NamedKinds {
    let mut named = NamedKinds::default();
    named.insert("TurnDirection", NamedKind::Enum);
    named.insert("Sprocket", NamedKind::Interface);
    named.insert("Point3d", NamedKind::Other);
    named
}

fn checked(detail: &MemberDetail, value: &GenericArg) -> Result<SetPlan, String> {
    let (at, named) = (at(), named());
    check(detail, &SetCall { at: &at, value, named: &named }).map_err(|r| r.to_string())
}

fn handle() -> GenericArg {
    GenericArg::Handle(HandleText::parse("obj-1-1-1-1").unwrap())
}

/// One value of every kind, in the order of the table below.
fn values() -> [GenericArg; 9] {
    [
        GenericArg::Scalar(Scalar::Text("0.02".to_owned())),
        GenericArg::Scalar(Scalar::Int(5)),
        GenericArg::Scalar(Scalar::Number(0.02)),
        GenericArg::Scalar(Scalar::Bool(true)),
        handle(),
        GenericArg::Null,
        GenericArg::Array(vec![Scalar::Int(1)]),
        GenericArg::Out,
        GenericArg::Missing,
    ]
}

#[test]
fn each_declared_type_takes_only_its_own_kind_of_value() {
    // Text, integer, number, boolean, handle, null; arrays, outputs and left-out values never.
    let table: [(&str, [bool; 6]); 8] = [
        ("BSTR", [true, false, false, false, false, false]),
        ("long", [false, true, false, false, false, false]),
        ("TurnDirection", [false, true, false, false, false, false]),
        ("double", [false, true, true, false, false, false]),
        ("VARIANT_BOOL", [false, false, false, true, false, false]),
        ("VARIANT", [true, true, true, true, true, true]),
        ("IDispatch*", [false, false, false, false, true, true]),
        ("Sprocket*", [false, false, false, false, true, true]),
    ];
    for (type_text, takes) in table {
        let property = property(type_text);
        for (at, value) in values().iter().enumerate() {
            let got = checked(&property, value);
            match takes.get(at) {
                Some(true) => assert_eq!(got, Ok(SetPlan { readable: true }), "{type_text} {at}"),
                Some(false) => {
                    let text = got.unwrap_err();
                    let words = format!("is declared {type_text} and takes");
                    assert!(text.contains(&words), "{type_text} {at}: {text}");
                }
                None => {
                    let text = got.unwrap_err();
                    assert!(text.starts_with("se_set writes one value"), "{type_text}: {text}");
                }
            }
        }
    }
}

#[test]
fn a_value_of_the_wrong_kind_is_refused_with_its_sentence() {
    let text = GenericArg::Scalar(Scalar::Text("0.02".to_owned()));
    assert_eq!(
        checked(&property("double"), &text),
        Err("Gear.Ratio (library DemoLib) is declared double and takes a number; a string was \
             given. Nothing was sent: Solid Edge converts a value of another type instead of \
             refusing it."
            .to_owned())
    );
    let array = GenericArg::Array(Vec::new());
    assert_eq!(
        checked(&property("VARIANT"), &array),
        Err("se_set writes one value: a boolean, a number, a string, an object handle \
             ({\"handle\": \"obj-...\"}) or null (no object); an array was given. Nothing was \
             sent."
            .to_owned())
    );
}

#[test]
fn members_se_set_does_not_write_are_refused_with_their_sentences() {
    let ratio = "Gear.Ratio (library DemoLib)";
    let index = ParamInfo {
        name: "Index".to_owned(),
        type_text: Some("long".to_owned()),
        direction: Some(Direction::In),
        optional: false,
        default_value: None,
        description: None,
    };
    let indexed = MemberDetail { params: vec![index], ..property("double") };
    let cases = [
        (
            detail(MemberKind::Property, &["get"], "double"),
            format!(
                "{ratio} has no put accessor in the type library, so se_set does not write it; \
                 nothing was sent. se_get reads it."
            ),
        ),
        (
            detail(MemberKind::Method, &["method"], "double"),
            format!("{ratio} is a method, not a property: use se_call."),
        ),
        (
            detail(MemberKind::Event, &[], "double"),
            format!("{ratio} is an event; events cannot be read or called."),
        ),
        (
            indexed,
            format!(
                "{ratio} takes parameters (an indexed property), which se_set does not write in \
                 this version; nothing was sent."
            ),
        ),
        (
            property("Point3d"),
            format!("{ratio} is declared Point3d, a type se_set cannot pass; nothing was sent."),
        ),
        (
            property("DATE"),
            format!("{ratio} is declared DATE, a type se_set cannot pass; nothing was sent."),
        ),
        (
            property("SAFEARRAY(double)"),
            format!(
                "{ratio} is declared SAFEARRAY(double), a type se_set cannot pass; nothing was \
                 sent."
            ),
        ),
    ];
    let value = GenericArg::Scalar(Scalar::Number(3.0));
    for (detail, expected) in cases {
        assert_eq!(checked(&detail, &value), Err(expected));
    }
    let no_type = MemberDetail { return_type: None, ..property("double") };
    let text = checked(&no_type, &value).unwrap_err();
    assert!(text.contains("is declared with no type, a type se_set cannot pass"), "{text}");
}

#[test]
fn a_property_without_a_get_accessor_is_written_but_not_read() {
    let write_only = detail(MemberKind::Property, &["put"], "double");
    let value = GenericArg::Scalar(Scalar::Int(3));
    assert_eq!(checked(&write_only, &value), Ok(SetPlan { readable: false }));
    let field = detail(MemberKind::Property, &["field", "put"], "double");
    assert_eq!(checked(&field, &value), Ok(SetPlan { readable: true }));
}

#[test]
fn the_named_types_include_the_property_type() {
    let mut detail = property("TurnDirection");
    detail.params = vec![ParamInfo {
        name: "Index".to_owned(),
        type_text: Some("Sprocket*".to_owned()),
        direction: Some(Direction::In),
        optional: false,
        default_value: None,
        description: None,
    }];
    assert_eq!(named_types(&detail), ["Sprocket", "TurnDirection"]);
    assert!(named_types(&property("double")).is_empty());
}

#[test]
fn numbers_are_the_same_within_the_relative_tolerance() {
    let cases = [
        ((0.0, 0.0), true),
        ((1.0, 1.0 + 1e-12), true),
        ((1.0, 1.0 + 1e-6), false),
        ((1e9, 1e9 + 0.5), true),
        ((1e9, 1e9 + 2.0), false),
        ((-0.02, -0.02), true),
        ((0.02, -0.02), false),
        ((0.0, 1e-300), false),
    ];
    for ((a, b), expected) in cases {
        assert_eq!(close(a, b), expected, "{a} {b}");
    }
}

#[test]
fn a_value_read_back_says_whether_the_value_sent_took() {
    let int = |n| GenericArg::Scalar(Scalar::Int(n));
    let read = |value| Reading::Value(value);
    let text = |t: &str| GenericValue::Text(t.to_owned());
    let gear = Some(ObjectType { name: "Gear".to_owned(), library: "DemoLib".to_owned() });
    let cases = [
        (int(3), read(GenericValue::Number(3.0)), Some(true)),
        (int(3), read(GenericValue::Int(3)), Some(true)),
        (int(99), read(GenericValue::Int(0)), Some(false)),
        (GenericArg::Scalar(Scalar::Number(0.02)), read(GenericValue::Number(0.02)), Some(true)),
        (GenericArg::Scalar(Scalar::Number(2.5)), read(GenericValue::Int(2)), Some(false)),
        // A single-precision property stores 0.02 as this number.
        (
            GenericArg::Scalar(Scalar::Number(0.02)),
            read(GenericValue::Number(0.019_999_999_552_965_164)),
            Some(true),
        ),
        (
            GenericArg::Scalar(Scalar::Number(0.02)),
            read(GenericValue::Number(0.020_000_01)),
            Some(false),
        ),
        (
            GenericArg::Scalar(Scalar::Number(0.02)),
            read(GenericValue::Number(f64::INFINITY)),
            Some(false),
        ),
        (
            GenericArg::Scalar(Scalar::Number(0.02)),
            read(GenericValue::Number(f64::NAN)),
            Some(false),
        ),
        (GenericArg::Scalar(Scalar::Text("Spur".to_owned())), read(text("Spur")), Some(true)),
        (GenericArg::Scalar(Scalar::Text("Spur".to_owned())), read(text("spur")), Some(false)),
        (GenericArg::Scalar(Scalar::Text("5".to_owned())), read(GenericValue::Int(5)), Some(false)),
        (GenericArg::Scalar(Scalar::Bool(true)), read(GenericValue::Bool(true)), Some(true)),
        (GenericArg::Scalar(Scalar::Bool(true)), read(GenericValue::Int(1)), Some(false)),
        (GenericArg::Null, read(GenericValue::Nothing), Some(true)),
        (GenericArg::Null, Reading::Object(gear.clone()), Some(false)),
        (handle(), Reading::Object(gear), None),
        (handle(), read(GenericValue::Nothing), Some(false)),
        (int(3), Reading::Object(None), Some(false)),
        (int(3), Reading::NotReadable, None),
        (int(3), Reading::Failed("it failed".to_owned()), None),
    ];
    for (sent, now, expected) in cases {
        assert_eq!(took(&sent, &now), expected, "{sent:?} {now:?}");
    }
}

#[test]
fn set_refusals_stay_small() {
    assert!(std::mem::size_of::<GenericRefusal>() <= 128);
}
