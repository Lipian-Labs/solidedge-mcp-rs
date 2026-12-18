// SPDX-License-Identifier: MIT OR Apache-2.0
//! Test helpers of the coverage report (test code only).

use se_index::db::{MemberDetail, MemberKind};

/// A member of an invented type with a signature and no parameters.
pub(crate) fn member(name: &str, kind: MemberKind, accessors: &[&str]) -> MemberDetail {
    MemberDetail {
        library: "DemoLib".to_owned(),
        type_name: "Widget".to_owned(),
        declared_in: "Widget".to_owned(),
        name: name.to_owned(),
        kind,
        access: None,
        accessors: accessors.iter().map(|a| (*a).to_owned()).collect(),
        dispid: None,
        signature: Some(String::new()),
        return_type: None,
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
