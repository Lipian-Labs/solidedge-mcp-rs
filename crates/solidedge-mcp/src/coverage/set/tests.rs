// SPDX-License-Identifier: MIT OR Apache-2.0
//! What `se_set` does with invented writable properties, by its own checks.

use se_index::db::{Direction, MemberKind, ParamInfo};

use super::*;
use crate::backend::generic::signature::NamedKind;
use crate::coverage::testing::member;

/// A property of `Widget` named `name` with `accessors`, declared `type_text`.
fn property(name: &str, accessors: &[&str], type_text: &str) -> MemberDetail {
    MemberDetail {
        return_type: Some(type_text.to_owned()),
        ..member(name, MemberKind::Property, accessors)
    }
}

fn named() -> NamedKinds {
    let mut named = NamedKinds::default();
    named.insert("TurnDirection", NamedKind::Enum);
    named.insert("Gear", NamedKind::Interface);
    named
}

#[test]
fn only_properties_with_a_put_accessor_are_judged() {
    let named = named();
    assert_eq!(set_verdict(&property("Ratio", &["get"], "double"), &named), None);
    assert_eq!(set_verdict(&member("Spin", MemberKind::Method, &["method"]), &named), None);
    let writes = Some(SetVerdict::Writes);
    assert_eq!(set_verdict(&property("Ratio", &["get", "put"], "double"), &named), writes);
    assert_eq!(set_verdict(&property("Hidden", &["put"], "BSTR"), &named), writes);
}

#[test]
fn each_refusal_of_se_set_is_its_reason() {
    let named = named();
    let index = ParamInfo {
        name: "Index".to_owned(),
        type_text: Some("long".to_owned()),
        direction: Some(Direction::In),
        optional: false,
        default_value: None,
        description: None,
    };
    let indexed =
        MemberDetail { params: vec![index], ..property("Tooth", &["get", "put"], "double") };
    let app = "Application".to_owned();
    let on_app = MemberDetail { type_name: app, ..property("Visible", &["put"], "long") };
    let restricted = MemberDetail { restricted: true, ..property("Secret", &["put"], "long") };
    let refused = |reason| Some(SetVerdict::Refused(reason));
    let cases = [
        (indexed, refused(SetReason::Parameters)),
        (property("Made", &["get", "put"], "DATE"), refused(SetReason::Type)),
        (property("Spokes", &["get", "put"], "SAFEARRAY(double)"), refused(SetReason::Type)),
        (on_app, refused(SetReason::Application)),
        (property("Dirty", &["get", "put"], "VARIANT_BOOL"), refused(SetReason::DeniedName)),
        (restricted, refused(SetReason::Other)),
        (property("Turn", &["get", "put"], "TurnDirection"), Some(SetVerdict::Writes)),
        (property("Driver", &["get", "put"], "Gear*"), Some(SetVerdict::Writes)),
        (property("Tag", &["get", "put"], "VARIANT"), Some(SetVerdict::Writes)),
    ];
    for (detail, expected) in cases {
        assert_eq!(set_verdict(&detail, &named), expected, "{}", detail.name);
    }
}

#[test]
fn set_counts_add_up() {
    let mut counts = SetCounts::default();
    counts.add(SetVerdict::Writes);
    counts.add(SetVerdict::Refused(SetReason::DeniedName));
    counts.add(SetVerdict::Writes);
    assert_eq!(counts.total(), 3);
    assert_eq!(counts.get(SetVerdict::Writes), 2);
    assert_eq!(counts.get(SetVerdict::Refused(SetReason::Type)), 0);
}
