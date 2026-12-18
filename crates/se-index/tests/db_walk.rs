// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests for `Index::walk_dispatchable` on a small index built from the invented IDL below and
//! two invented help pages. Every expected value is written by hand from that text.

use std::fs;
use std::path::PathBuf;

use se_index::db::{DbError, Index, IndexBuilder, MemberKind, WalkSkipped};
use se_index::help::{HelpPage, PageOutcome, parse_page_str};
use se_index::idl::{ParseOptions, parse_idl};

/// A twinned dispinterface, its event interface and class, a dual interface and a plain one.
const IDL: &str = r#"
    [uuid(7A6B5C4D-0000-4000-8000-00000000C001)]
    library WidgetLib {
        [uuid(7A6B5C4D-0000-4000-8000-00000000C002)]
        dispinterface Widget {
            properties:
            methods:
                [id(1), propget] long Size();
                [id(1), propput] void Size([in] long rhs);
                [id(2)] void Spin([in] double Turns);
        };
        [odl, uuid(7A6B5C4D-0000-4000-8000-00000000C003), hidden]
        interface _IWidgetAuto : IUnknown {
            [propget] HRESULT _stdcall Size([out, retval] long* Size);
            [propput] HRESULT _stdcall Size([in] long Size);
            HRESULT _stdcall Spin([in] double Turns);
        };
        [uuid(7A6B5C4D-0000-4000-8000-00000000C004)]
        dispinterface WidgetEvents {
            properties:
            methods:
                [id(1)] void Spun();
        };
        [uuid(7A6B5C4D-0000-4000-8000-00000000C005)]
        coclass WidgetClass {
            [default] dispinterface Widget;
            [default, source] dispinterface WidgetEvents;
        };
        [odl, uuid(7A6B5C4D-0000-4000-8000-00000000C006), dual]
        interface IDualKnob : IDispatch {
            [id(1), propget] HRESULT _stdcall Turns([out, retval] long* Turns);
        };
        [odl, uuid(7A6B5C4D-0000-4000-8000-00000000C007)]
        interface IPlainSocket : IUnknown {
            HRESULT _stdcall Plug();
            HRESULT _stdcall Unplug();
        };
    };
"#;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A fresh, empty scratch folder under the target directory.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("walk-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A member help page in the shape the help extractor reads.
    pub(crate) fn member_page(file: &str, title: &str) -> HelpPage {
        let html = format!(
            "<html><body><div class=\"i-page-title-text\">{title}</div>\
             <div id=\"i-body-content\"><div id=\"i-description-section-content\">\
             <div class=\"i-description-content\">Invented.</div></div></div></body></html>"
        );
        match parse_page_str(file, &html) {
            PageOutcome::Parsed(page) => *page,
            PageOutcome::Skipped { reason, .. } => panic!("{file} skipped: {reason:?}"),
        }
    }

    /// The index of [`IDL`], with a help page for a member the signatures lack and one for a
    /// type they lack.
    pub(crate) fn index(name: &str) -> Index {
        let path = scratch(name).join("index.sqlite");
        let mut builder = IndexBuilder::create(&path).unwrap();
        for library in &parse_idl(IDL, &ParseOptions::default()).unwrap().libraries {
            builder.add_library(library).unwrap();
        }
        let pages = [
            member_page("WidgetLib~Widget~Wiggle.html", "Wiggle Method"),
            member_page("WidgetLib~Ghost~Boo.html", "Boo Method"),
        ];
        for page in &pages {
            builder.add_help_page(page).unwrap();
        }
        builder.finish().unwrap();
        Index::open(&path).unwrap()
    }
}

use support::*;

#[test]
fn every_member_of_a_dispatchable_type_is_visited_once() {
    let index = index("once");
    let mut seen = Vec::new();
    let skipped = index
        .walk_dispatchable::<DbError>(&mut |d| {
            seen.push((d.type_name.clone(), d.name.clone(), d.kind, d.help_only));
            Ok(())
        })
        .unwrap();
    // `MemberKind` has no order: sort by type and member name, unique here.
    seen.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let row = |t: &str, m: &str, kind, help_only| (t.to_owned(), m.to_owned(), kind, help_only);
    assert_eq!(
        seen,
        [
            row("IDualKnob", "Turns", MemberKind::Property, false),
            row("Widget", "Size", MemberKind::Property, false),
            row("Widget", "Spin", MemberKind::Method, false),
            row("Widget", "Wiggle", MemberKind::Method, true),
            row("WidgetEvents", "Spun", MemberKind::Event, false),
        ]
    );
    assert_eq!(
        skipped,
        WalkSkipped { plain_interfaces: 1, plain_members: 2, help_only_elsewhere: 1 }
    );
}

#[test]
fn the_walk_answers_as_the_member_lookup_does() {
    let index = index("lookup");
    let mut seen = Vec::new();
    index
        .walk_dispatchable::<DbError>(&mut |d| {
            seen.push(d.clone());
            Ok(())
        })
        .unwrap();
    for detail in seen {
        let found = index.member(&detail.type_name, &detail.name, Some(&detail.library)).unwrap();
        assert_eq!(found, [detail]);
    }
}

/// A visitor's own error.
#[derive(Debug)]
enum Stop {
    Db,
    Visitor,
}

impl From<DbError> for Stop {
    fn from(_: DbError) -> Self {
        Self::Db
    }
}

#[test]
fn a_visitor_error_stops_the_walk() {
    let index = index("stop");
    let mut visits = 0_u32;
    let result = index.walk_dispatchable::<Stop>(&mut |_| {
        visits = visits.saturating_add(1);
        Err(Stop::Visitor)
    });
    assert!(matches!(result, Err(Stop::Visitor)));
    assert_eq!(visits, 1);
}
