// SPDX-License-Identifier: MIT OR Apache-2.0
//! Verdicts of hand-made index entries with invented names.

use se_index::db::{Access, Direction, ParamInfo};

use super::*;
use crate::coverage::testing::member;

fn param(type_text: &str, direction: Direction) -> ParamInfo {
    ParamInfo {
        name: "Value".to_owned(),
        type_text: Some(type_text.to_owned()),
        direction: Some(direction),
        optional: false,
        default_value: None,
        description: None,
    }
}

fn method(name: &str, params: &[&str]) -> MemberDetail {
    let mut m = member(name, MemberKind::Method, &["method"]);
    m.params = params.iter().map(|t| param(t, Direction::In)).collect();
    m
}

fn property(accessors: &[&str], params: &[&str]) -> MemberDetail {
    let mut m = member("Girth", MemberKind::Property, accessors);
    m.params = params.iter().map(|t| param(t, Direction::In)).collect();
    m
}

/// The named types the cases use: an enumeration, an interface, a record, an alias of a
/// record, and an alias of a number.
fn named() -> NamedKinds {
    let mut kinds = NamedKinds::default();
    kinds.insert("SpinDirection", NamedKind::Enum);
    kinds.insert("Gear", NamedKind::Interface);
    kinds.insert("Point3", NamedKind::Other);
    kinds.insert("PointAlias", NamedKind::Alias("Point3".to_owned()));
    kinds.insert("Length", NamedKind::Alias("double".to_owned()));
    kinds
}

const fn refused(refusal: Refusal) -> Verdict {
    Verdict::Refused(refusal)
}

const fn parameter(reason: ParamReason) -> Verdict {
    Verdict::Refused(Refusal::Parameter(reason))
}

#[test]
fn each_member_gets_the_first_verdict_that_applies() {
    let help_only = MemberDetail { help_only: true, signature: None, ..method("Spin", &[]) };
    let restricted = MemberDetail { restricted: true, ..method("Spin", &[]) };
    let vararg = MemberDetail { vararg: true, ..method("Spin", &["VARIANT"]) };
    let mut by_ref = method("Spin", &["double"]);
    by_ref.params.push(param("double*", Direction::Out));
    let restricted_event =
        MemberDetail { restricted: true, ..member("Spun", MemberKind::Event, &[]) };
    let cases: Vec<(&str, MemberDetail, Verdict)> = vec![
        ("readable property", property(&["get"], &[]), Verdict::Get),
        ("field", property(&["field"], &[]), Verdict::Get),
        ("read-write property", property(&["get", "put"], &[]), Verdict::Get),
        ("indexed property", property(&["get"], &["long"]), Verdict::Get),
        ("method", method("Spin", &["double", "SpinDirection", "Gear*", "Length"]), Verdict::Call),
        (
            "method of plain values",
            method("Add", &["BSTR", "VARIANT_BOOL", "SAFEARRAY(double)"]),
            Verdict::Call,
        ),
        ("help only", help_only, refused(Refusal::HelpOnly)),
        ("restricted", restricted, refused(Refusal::Restricted)),
        ("restricted before event", restricted_event, refused(Refusal::Restricted)),
        ("event", member("Spun", MemberKind::Event, &[]), refused(Refusal::Event)),
        ("write-only property", property(&["put"], &[]), refused(Refusal::WriteOnly)),
        ("variable arguments", vararg, refused(Refusal::VariableArguments)),
        ("by reference", by_ref, refused(Refusal::ByReference)),
        ("constant", member("Pi", MemberKind::Constant, &["const"]), refused(Refusal::Other)),
        ("denied", method("SaveAll", &[]), refused(Refusal::Denied)),
        ("type before deny", method("SaveAll", &["DATE"]), parameter(ParamReason::DateLike)),
    ];
    for (what, detail, expected) in cases {
        assert_eq!(verdict(&detail, &named()), expected, "{what}");
    }
}

#[test]
fn parameter_types_that_cannot_be_passed_are_sorted_by_reason() {
    let cases = [
        ("SAFEARRAY(IDispatch*)", ParamReason::ArrayOfObjects),
        ("SAFEARRAY(Gear*)*", ParamReason::ArrayOfObjects),
        ("Point3", ParamReason::NamedType),
        ("PointAlias", ParamReason::NamedType),
        ("SAFEARRAY(Point3)", ParamReason::NamedType),
        ("Unheard", ParamReason::NamedType),
        ("DATE", ParamReason::DateLike),
        ("CURRENCY", ParamReason::DateLike),
        ("DECIMAL", ParamReason::DateLike),
        ("SAFEARRAY(DATE)", ParamReason::DateLike),
        ("IDispatch", ParamReason::Other),
        ("Gear", ParamReason::Other),
        ("SCODE", ParamReason::Other),
        ("long**", ParamReason::Other),
        ("SAFEARRAY(SAFEARRAY(long))", ParamReason::Other),
    ];
    for (type_text, expected) in cases {
        let detail = method("Spin", &[type_text]);
        assert_eq!(verdict(&detail, &named()), parameter(expected), "{type_text:?}");
    }
}

#[test]
fn every_class_the_tools_pass_gets_an_argument_that_fits() {
    // One parameter of each class the tools can pass: the sample argument must fit, or the
    // verdict would be a refusal.
    let passable = ["BSTR", "long", "double", "VARIANT_BOOL", "VARIANT", "Gear*", "SAFEARRAY(int)"];
    for type_text in passable {
        let detail = method("Spin", &[type_text]);
        assert_eq!(verdict(&detail, &named()), Verdict::Call, "{type_text}");
    }
}

#[test]
fn modes_allow_what_the_permission_mode_allows() {
    let cases = [
        (Mode::ReadOnly, "Item", true),
        (Mode::ReadOnly, "Spin", false),
        (Mode::Engineer, "item", true),
        (Mode::Engineer, "Spin", false),
        (Mode::Full, "Spin", true),
        (Mode::Full, "SaveAll", false),
    ];
    for (mode, name, expected) in cases {
        assert_eq!(mode_allows(mode, name), expected, "{mode:?} {name}");
    }
}

#[test]
fn writable_properties_have_a_setter() {
    let cases = [
        (property(&["get"], &[]), false),
        (property(&["get", "put"], &[]), true),
        (property(&["putref"], &[]), true),
        (method("Spin", &[]), false),
    ];
    for (detail, expected) in cases {
        assert_eq!(is_writable_property(&detail), expected, "{:?}", detail.accessors);
    }
    // The access column plays no part: the accessors decide.
    let odd = MemberDetail { access: Some(Access::ReadOnly), ..property(&["put"], &[]) };
    assert!(is_writable_property(&odd));
}
