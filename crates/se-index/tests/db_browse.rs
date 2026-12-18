// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests for `Index::browse_types` on a small index built from the invented IDL below. Every
//! expected value is written by hand from that text.

use std::fs;
use std::path::PathBuf;

use se_index::db::{DbError, Index, IndexBuilder, TypeKind};
use se_index::idl::{ParseOptions, parse_idl};

/// A twinned dispinterface, an enumeration, a class and a second interface.
const IDL: &str = r#"
    [uuid(7A6B5C4D-0000-4000-8000-00000000D001)]
    library WidgetLib {
        typedef [uuid(7A6B5C4D-0000-4000-8000-00000000D002)]
        enum {
            spinLeft = 1,
            spinRight = 2
        } SpinDirection;
        [uuid(7A6B5C4D-0000-4000-8000-00000000D003)]
        dispinterface Widget {
            properties:
            methods:
                [id(1), propget] long Size();
                [id(2)] void Spin([in] double Turns);
        };
        [odl, uuid(7A6B5C4D-0000-4000-8000-00000000D004), hidden]
        interface _IWidgetAuto : IUnknown {
            [propget] HRESULT _stdcall Size([out, retval] long* Size);
            HRESULT _stdcall Spin([in] double Turns);
        };
        [uuid(7A6B5C4D-0000-4000-8000-00000000D005)]
        coclass WidgetClass {
            [default] dispinterface Widget;
        };
        [odl, uuid(7A6B5C4D-0000-4000-8000-00000000D006), dual]
        interface IKnob : IDispatch {
            [id(1), propget] HRESULT _stdcall WidgetCount([out, retval] long* Count);
        };
    };
"#;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The index of [`IDL`], in a fresh scratch folder under the target directory.
    pub(crate) fn index(name: &str) -> Index {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("browse-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("index.sqlite");
        let mut builder = IndexBuilder::create(&path).unwrap();
        for library in &parse_idl(IDL, &ParseOptions::default()).unwrap().libraries {
            builder.add_library(library).unwrap();
        }
        builder.finish().unwrap();
        Index::open(&path).unwrap()
    }

    /// `(name, kind, name_matched)` of each entry, in the order returned.
    pub(crate) fn listed(index: &Index, text: &str) -> Vec<(String, TypeKind, bool)> {
        index
            .browse_types(text)
            .unwrap()
            .into_iter()
            .map(|e| {
                assert_eq!(e.library, "WidgetLib");
                (e.name, e.kind, e.name_matched)
            })
            .collect()
    }
}

use support::*;

fn row(name: &str, kind: TypeKind, name_matched: bool) -> (String, TypeKind, bool) {
    (name.to_owned(), kind, name_matched)
}

#[test]
fn without_text_every_twin_group_is_listed_once_by_name() {
    let index = index("all");
    for text in ["", "   "] {
        assert_eq!(
            listed(&index, text),
            [
                row("IKnob", TypeKind::Interface, true),
                row("SpinDirection", TypeKind::Enum, true),
                row("Widget", TypeKind::Dispinterface, true),
                row("WidgetClass", TypeKind::Coclass, true),
            ]
        );
    }
}

#[test]
fn a_type_name_matches_exact_first_then_prefix_then_members() {
    let index = index("names");
    // `Widget` exactly, `WidgetClass` by prefix, `IKnob` only through its member `WidgetCount`.
    // The twin `_IWidgetAuto` contains the text too and counts for its group, `Widget`.
    assert_eq!(
        listed(&index, " wIDget "),
        [
            row("Widget", TypeKind::Dispinterface, true),
            row("WidgetClass", TypeKind::Coclass, true),
            row("IKnob", TypeKind::Interface, false),
        ]
    );
}

#[test]
fn a_twin_name_answers_for_its_group() {
    let index = index("twin");
    assert_eq!(listed(&index, "_iwidgetauto"), [row("Widget", TypeKind::Dispinterface, true)]);
}

#[test]
fn member_and_enum_value_names_find_their_type() {
    let index = index("members");
    // `Spin` is a member of `Widget` and starts `SpinDirection` and its two values.
    assert_eq!(
        listed(&index, "spin"),
        [row("SpinDirection", TypeKind::Enum, true), row("Widget", TypeKind::Dispinterface, false)]
    );
    assert_eq!(listed(&index, "spinRight"), [row("SpinDirection", TypeKind::Enum, false)]);
    assert_eq!(listed(&index, "no such name"), []);
}

#[test]
fn an_overlong_text_is_refused() {
    let index = index("long");
    let text = "x".repeat(se_index::db::MAX_NAME_BYTES + 1);
    assert!(matches!(index.browse_types(&text), Err(DbError::InputTooLong { .. })));
}
