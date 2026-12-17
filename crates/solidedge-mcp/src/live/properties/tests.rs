// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_properties` text, written out by hand. Names and values are invented.

use super::*;
use crate::backend::DocumentKind;
use crate::backend::properties::{PropertyInfo, PropertySetInfo};

fn widget() -> DocumentHeader {
    DocumentHeader { name: Some("Widget.par".to_owned()), kind: Some(DocumentKind::Part) }
}

fn t(text: &str) -> Option<Text> {
    Some(Text::new(text))
}

fn sets(
    total: usize,
    offset: usize,
    names: &[(&str, Option<usize>)],
) -> DocumentRead<PropertySetList> {
    DocumentRead::Read {
        document: widget(),
        data: PropertySetList {
            total,
            offset,
            sets: names.iter().map(|(n, c)| PropertySetInfo { name: t(n), count: *c }).collect(),
            unreadable: 0,
        },
    }
}

#[test]
fn property_sets_are_listed_with_their_sizes() {
    let read = sets(3, 0, &[("Summary", Some(2)), ("Custom", Some(1)), ("Project", None)]);
    assert_eq!(
        property_sets(&read, 24_000).unwrap(),
        "Property sets of \"Widget.par\" (part): 3\n\
         - \"Summary\": 2 properties\n\
         - \"Custom\": 1 property\n\
         - \"Project\": size unknown\n\
         Next: se_properties with `set` lists the properties of one set.\n"
    );
    let read = sets(3, 1, &[("Custom", Some(1))]);
    assert_eq!(
        property_sets(&read, 24_000).unwrap(),
        "Property sets of \"Widget.par\" (part): 3; set 2 (offset 1)\n\
         - \"Custom\": 1 property\n\
         More: sets 3 to 3 are not shown; call again with offset=2.\n\
         Next: se_properties with `set` lists the properties of one set.\n"
    );
    assert_eq!(
        property_sets(&sets(3, 9, &[]), 24_000).unwrap(),
        "\"Widget.par\" (part) has 3 property sets; none at offset 9 (offsets run from 0 to 2).\n"
    );
    assert_eq!(
        property_sets(&sets(0, 0, &[]), 24_000).unwrap(),
        "\"Widget.par\" (part) has no property sets.\n"
    );
}

#[test]
fn no_active_document_and_a_wrong_kind_are_errors() {
    assert_eq!(
        property_sets(&DocumentRead::NoActiveDocument, 24_000).unwrap_err(),
        "No document is active in Solid Edge. Give `document` (se_documents lists the open \
         documents), or open one in Solid Edge."
    );
    let viewer = DocumentRead::WrongKind {
        document: DocumentHeader {
            name: Some("Look.asm".to_owned()),
            kind: Some(DocumentKind::AssemblyViewer),
        },
    };
    assert_eq!(
        property_sets(&viewer, 24_000).unwrap_err(),
        "\"Look.asm\" (assembly viewer) cannot be read by se_properties: it reads documents of \
         every type except the viewer types and the unspecified type."
    );
}

fn custom(items: Vec<PropertyInfo>, total: usize, offset: usize) -> DocumentRead<SetLookup> {
    DocumentRead::Read {
        document: widget(),
        data: SetLookup::Found(PropertyList {
            set: t("Custom"),
            total,
            offset,
            items,
            unreadable: 0,
        }),
    }
}

#[test]
fn properties_show_values_with_their_types() {
    let items = vec![
        PropertyInfo {
            name: t("Supplier"),
            value: FieldValue::Text(Text::new("Acme \"Tools\"\u{7}")),
        },
        PropertyInfo { name: t("Mass"), value: FieldValue::Number(1.5) },
        PropertyInfo { name: t("Pieces"), value: FieldValue::Integer(-3) },
        PropertyInfo { name: t("Checked"), value: FieldValue::Boolean(true) },
        PropertyInfo { name: t("Released"), value: FieldValue::Date(46_024.5) },
        PropertyInfo { name: t("Notes"), value: FieldValue::Empty },
        PropertyInfo { name: t("Price"), value: FieldValue::Exact("12.3400".to_owned()) },
        PropertyInfo { name: t("Blob"), value: FieldValue::Unsupported(0x4008) },
        PropertyInfo { name: None, value: FieldValue::Unknown },
    ];
    assert_eq!(
        properties(&custom(items, 9, 0), "custom", 24_000).unwrap(),
        "Property set \"Custom\" of \"Widget.par\" (part): 9 properties\n\
         - \"Supplier\" = \"Acme \\\"Tools\\\"\\u{7}\" (text)\n\
         - \"Mass\" = 1.5 (number)\n\
         - \"Pieces\" = -3 (integer)\n\
         - \"Checked\" = true (boolean)\n\
         - \"Released\" = 2026-01-02T12:00:00 (date)\n\
         - \"Notes\" = empty\n\
         - \"Price\" = 12.3400 (exact decimal)\n\
         - \"Blob\" = (unsupported type 0x4008)\n\
         - (name unknown) = unknown\n\
         Dates are the stored local time, with no time zone.\n"
    );
}

#[test]
fn long_values_are_cut_per_value() {
    let long = "y".repeat(MAX_VALUE_CHARS + 50);
    let items = vec![PropertyInfo { name: t("Notes"), value: FieldValue::Text(Text::new(&long)) }];
    let text = properties(&custom(items, 1, 0), "Custom", 24_000).unwrap();
    assert!(
        text.contains(&format!(
            "- \"Notes\" = \"{}... ({} characters in all)\" (text)\n",
            "y".repeat(MAX_VALUE_CHARS),
            MAX_VALUE_CHARS + 50
        )),
        "{text}"
    );
    // Cut by the backend already: the note still gives the full length.
    let kept = Text { text: "z".repeat(10), chars: 99_999 };
    assert_eq!(shown(&kept, 20), "zzzzzzzzzz... (99999 characters in all)");
}

#[test]
fn the_answer_is_capped_on_a_row_boundary_with_its_footer() {
    let items: Vec<PropertyInfo> = (0..400)
        .map(|i| PropertyInfo {
            name: t(&format!("P{i:03}")),
            value: FieldValue::Text(Text::new(&"v".repeat(200))),
        })
        .collect();
    let text = properties(&custom(items, 1000, 100), "Custom", 24_000).unwrap();
    assert!(text.chars().count() <= 24_000, "{}", text.chars().count());
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 50 && rows < 400, "{rows}");
    assert!(text.lines().filter(|l| l.starts_with("- ")).all(|l| l.ends_with("(text)")));
    let last = 100 + rows;
    assert!(
        text.starts_with(&format!(
            "Property set \"Custom\" of \"Widget.par\" (part): 1000 properties; properties 101 \
             to {last} (offset 100)\n"
        )),
        "{}",
        text.lines().next().unwrap()
    );
    assert!(
        text.ends_with(&format!(
            "More: properties {} to 1000 are not shown (this answer reached its size limit); \
             call again with offset={last}.\n",
            last + 1
        )),
        "{text}"
    );
}

#[test]
fn a_missing_set_names_the_sets() {
    let read = DocumentRead::Read {
        document: widget(),
        data: SetLookup::Missing { names: vec![t("Summary"), None, t("Custom")], total: 3 },
    };
    assert_eq!(
        properties(&read, "Nope\u{202e}", 24_000).unwrap_err(),
        "No property set of \"Widget.par\" (part) is named \"Nope\\u{202e}\". Its property sets: \
         \"Summary\", (name unknown), \"Custom\". Set names are compared whole, ignoring case; \
         se_properties without `set` lists them."
    );
    let names: Vec<Option<Text>> = (0..MAX_SETS_SEARCHED).map(|i| t(&format!("S{i}"))).collect();
    let read =
        DocumentRead::Read { document: widget(), data: SetLookup::Missing { names, total: 300 } };
    let text = properties(&read, "Nope", 24_000).unwrap_err();
    assert!(text.contains("\"S19\" and 280 more."), "{text}");
    assert!(text.contains(" Only the first 256 of its 300 sets were searched."), "{text}");
}

#[test]
fn dates_and_odd_values() {
    assert_eq!(iso_date(0.0).as_deref(), Some("1899-12-30T00:00:00"));
    assert_eq!(iso_date(36_526.000_5).as_deref(), Some("2000-01-01T00:00:43.200"));
    assert_eq!(iso_date(9e9), None);
    assert_eq!(
        value_text(&FieldValue::Date(9e9), true),
        "(a date out of range, stored as 9000000000)"
    );
    assert_eq!(value_text(&FieldValue::Array(3), true), "(an array of 3 values, not shown)");
    assert_eq!(value_text(&FieldValue::Object, true), "(an object, not shown)");
    assert_eq!(value_text(&FieldValue::Error(-2_147_352_572), true), "(error code 0x80020004)");
    assert_eq!(value_text(&FieldValue::Number(0.05), false), "0.05");
}

#[test]
fn a_selected_document_is_handed_over_with_its_position_and_identity() {
    let mut doc = DocumentInfo {
        name: Some("Part1".to_owned()),
        full_path: Some(String::new()),
        ..DocumentInfo::default()
    };
    let at = |full: Option<&str>| DocumentRef::At {
        index: 4,
        name: Some("Part1".to_owned()),
        full_path: full.map(str::to_owned),
    };
    assert_eq!(document_ref(&doc, 4), Ok(at(Some(""))));
    doc.full_path = Some("C:\\Work\\Part1.par".to_owned());
    assert_eq!(document_ref(&doc, 4), Ok(at(Some("C:\\Work\\Part1.par"))));
    doc.full_path = None;
    assert!(
        document_ref(&doc, 4)
            .unwrap_err()
            .starts_with("Solid Edge did not give the full path of \"Part1\"")
    );
}

fn unknown() -> PropertyInfo {
    PropertyInfo { name: None, value: FieldValue::Unknown }
}

/// The backend keeps one row per position, unreadable ones included, so the next offset
/// follows positions: no repeat and no gap, also when a whole window is unreadable.
#[test]
fn unreadable_properties_keep_their_place_in_the_paging() {
    let mut read =
        custom(vec![unknown(), PropertyInfo { name: t("B"), value: FieldValue::Integer(2) }], 5, 0);
    if let DocumentRead::Read { data: SetLookup::Found(list), .. } = &mut read {
        list.unreadable = 1;
    }
    assert_eq!(
        properties(&read, "Custom", 24_000).unwrap(),
        "Property set \"Custom\" of \"Widget.par\" (part): 5 properties; properties 1 to 2 \
         (offset 0)\n\
         - (name unknown) = unknown\n\
         - \"B\" = 2 (integer)\n\
         More: properties 3 to 5 are not shown; call again with offset=2.\n\
         1 of these properties could not be read.\n"
    );
    let mut read = custom(vec![unknown(), unknown()], 5, 2);
    if let DocumentRead::Read { data: SetLookup::Found(list), .. } = &mut read {
        list.unreadable = 2;
    }
    let text = properties(&read, "Custom", 24_000).unwrap();
    assert!(text.contains("properties 3 to 4 (offset 2)\n"), "{text}");
    assert!(text.contains("call again with offset=4.\n"), "{text}");
    // The sets list works the same way.
    let mut read = sets(4, 0, &[("Summary", Some(2))]);
    if let DocumentRead::Read { data, .. } = &mut read {
        data.sets.insert(0, PropertySetInfo::default());
        data.unreadable = 1;
    }
    let text = property_sets(&read, 24_000).unwrap();
    assert!(text.contains("- (name unknown): size unknown\n"), "{text}");
    assert!(text.contains("call again with offset=2.\n"), "{text}");
    assert!(text.contains("1 of these sets could not be read.\n"), "{text}");
}
