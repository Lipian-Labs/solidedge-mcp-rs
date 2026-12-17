// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variables` text, written out by hand. Names and values are invented.

use super::*;
use crate::backend::DocumentKind;
use crate::backend::properties::{DocumentHeader, FieldValue, Text};
use crate::backend::variables::{FilterScan, VariableKind};

fn t(text: &str) -> Option<Text> {
    Some(Text::new(text))
}

fn entry(position: usize, name: &str, kind: VariableKind, value: f64) -> VariableInfo {
    VariableInfo {
        position,
        kind: Some(kind),
        name: t(name),
        value: FieldValue::Number(value),
        units: Some(1),
        formula: t(""),
        exposed: Some(false),
        expose_name: None,
    }
}

fn table(entries: Vec<VariableInfo>, total: usize, offset: usize) -> DocumentRead<VariableTable> {
    DocumentRead::Read {
        document: DocumentHeader {
            name: Some("Frame.asm".to_owned()),
            kind: Some(DocumentKind::Assembly),
        },
        data: VariableTable {
            source: VariableSource::Query,
            total,
            offset,
            end: offset.saturating_add(entries.len()),
            entries,
            unreadable: 0,
            filter: None,
        },
    }
}

#[test]
fn entries_show_kind_value_units_formula_and_exposed_name() {
    let mut exposed = entry(0, "Width", VariableKind::Variable, 0.05);
    exposed.exposed = Some(true);
    exposed.expose_name = t("W \"outer\"");
    let mut dim = entry(1, "V12", VariableKind::Dimension, 0.1);
    dim.formula = t("Width*2");
    let mut odd = entry(2, "Turn", VariableKind::Other(7), 1.25);
    odd.units = Some(2);
    let mut unknown = entry(3, "Spare", VariableKind::Variable, 0.0);
    unknown.kind = None;
    unknown.name = None;
    unknown.value = FieldValue::Text(Text::new("abc"));
    unknown.units = Some(99);
    unknown.formula = None;
    unknown.exposed = None;
    let mut no_units = entry(4, "Count", VariableKind::Variable, 3.0);
    no_units.units = None;
    no_units.exposed = Some(true);
    let read = table(vec![exposed, dim, odd, unknown, no_units], 5, 0);
    assert_eq!(
        variables(&read, None, 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 5 entries\n\
         Values are Solid Edge's internal values, not converted to the document's display \
         units.\n\
         - \"Width\": variable = 0.05 (units: distance); exposed as \"W \\\"outer\\\"\"\n\
         - \"V12\": dimension = 0.1 (units: distance); formula \"Width*2\"\n\
         - \"Turn\": object type 7 = 1.25 (units: angle)\n\
         - (name unknown): kind unknown = \"abc\" (units type 99); formula unknown; exposed \
         unknown\n\
         - \"Count\": variable = 3 (units unknown); exposed (name unknown)\n"
    );
}

#[test]
fn windows_filters_and_the_collection_note() {
    let read = table(vec![entry(1, "B", VariableKind::Variable, 2.0)], 3, 1);
    assert_eq!(
        variables(&read, None, 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 3 entries; entry 2 (offset 1)\n\
         Values are Solid Edge's internal values, not converted to the document's display \
         units.\n\
         - \"B\": variable = 2 (units: distance)\n\
         More: entries 3 to 3 are not shown; call again with offset=2.\n"
    );
    let mut read = table(vec![entry(7, "Len2", VariableKind::Variable, 2.0)], 2500, 0);
    if let DocumentRead::Read { data, .. } = &mut read {
        data.filter = Some(FilterScan { scanned: 2000, matched: 2 });
        data.source = VariableSource::Collection;
        data.unreadable = 1;
    }
    assert_eq!(
        variables(&read, Some("len"), 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 2 of 2500 entries match \"len\" (only the \
         first 2000 entries were searched; at most 2000 are); match 1 (offset 0)\n\
         Values are Solid Edge's internal values, not converted to the document's display \
         units.\n\
         - \"Len2\": variable = 2 (units: distance)\n\
         More: matches 2 to 2 are not shown; call again with offset=1.\n\
         The variable table's query was not answered, so these are the variables collection's \
         entries: variables only (no dimensions), unnamed internal ones included.\n\
         1 entry of those searched could not be read, so their names were not matched.\n"
    );
    let mut none = table(vec![], 4, 0);
    if let DocumentRead::Read { data, .. } = &mut none {
        data.filter = Some(FilterScan { scanned: 4, matched: 0 });
    }
    assert_eq!(
        variables(&none, Some("zz"), 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 0 of 4 entries match \"zz\".\n"
    );
    assert_eq!(
        variables(&table(vec![], 4, 10), None, 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 4 entries; none at offset 10 (offsets run \
         from 0 to 3).\n"
    );
    assert_eq!(
        variables(&table(vec![], 0, 0), None, 24_000).unwrap(),
        "\"Frame.asm\" (assembly) has no variables or dimensions in its variable table.\n"
    );
}

#[test]
fn a_draft_is_refused_with_the_kinds_that_work() {
    let read = DocumentRead::WrongKind {
        document: DocumentHeader {
            name: Some("Sheet.dft".to_owned()),
            kind: Some(DocumentKind::Draft),
        },
    };
    assert_eq!(
        variables(&read, None, 24_000).unwrap_err(),
        "\"Sheet.dft\" (draft) cannot be read by se_variables: it reads part, sheet metal and \
         assembly documents (also their weldment and synchronous types)."
    );
}

#[test]
fn a_long_table_is_cut_on_a_row_boundary() {
    let entries: Vec<VariableInfo> = (0..500)
        .map(|i| {
            let mut e = entry(i, &format!("N{i:03}"), VariableKind::Variable, 1.0);
            e.formula = Some(Text::new(&"f".repeat(300)));
            e
        })
        .collect();
    let text = variables(&table(entries, 500, 0), None, 24_000).unwrap();
    assert!(text.chars().count() <= 24_000);
    let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
    assert!(rows.iter().all(|r| r.ends_with("\"")), "a row was cut");
    let shown = rows.len();
    assert!(
        text.ends_with(&format!(
            "More: entries {} to 500 are not shown (this answer reached its size limit); call \
             again with offset={shown}.\n",
            shown + 1
        )),
        "{text}"
    );
}

/// A table whose window `offset..end` read `entries`, the rest of it unreadable.
fn gappy(
    entries: Vec<VariableInfo>,
    total: usize,
    offset: usize,
    end: usize,
) -> DocumentRead<VariableTable> {
    let mut read = table(entries, total, offset);
    if let DocumentRead::Read { data, .. } = &mut read {
        data.unreadable = end.saturating_sub(offset).saturating_sub(data.entries.len());
        data.end = end;
    }
    read
}

#[test]
fn an_unreadable_entry_neither_repeats_nor_skips_a_row_on_the_next_page() {
    // limit=2: entry 0 unreadable, entry 1 read; the next page starts at 2, not 1.
    let first = gappy(vec![entry(1, "B", VariableKind::Variable, 2.0)], 4, 0, 2);
    assert_eq!(
        variables(&first, None, 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 4 entries; entries 1 to 2 (offset 0)\n\
         Values are Solid Edge's internal values, not converted to the document's display \
         units.\n\
         - \"B\": variable = 2 (units: distance)\n\
         More: entries 3 to 4 are not shown; call again with offset=2.\n\
         1 entry in this window could not be read.\n"
    );
    let second = gappy(
        vec![
            entry(2, "C", VariableKind::Variable, 3.0),
            entry(3, "D", VariableKind::Variable, 4.0),
        ],
        4,
        2,
        4,
    );
    let text = variables(&second, None, 24_000).unwrap();
    assert!(
        text.starts_with(
            "Variable table of \"Frame.asm\" (assembly): 4 entries; entries 3 to 4 (offset 2)\n"
        ),
        "{text}"
    );
    assert!(!text.contains("More:"), "{text}");
}

#[test]
fn a_window_of_unreadable_entries_still_offers_the_rest() {
    let read = gappy(vec![], 5, 0, 2);
    assert_eq!(
        variables(&read, None, 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 5 entries; entries 1 to 2 (offset 0)\n\
         No entry in this window could be read.\n\
         More: entries 3 to 5 are not shown; call again with offset=2.\n\
         2 entries in this window could not be read.\n"
    );
    // The last window: nothing more to offer.
    let text = variables(&gappy(vec![], 5, 3, 5), None, 24_000).unwrap();
    assert!(
        text.contains("entries 4 to 5 (offset 3)\nNo entry in this window could be read.\n"),
        "{text}"
    );
    assert!(!text.contains("More:"), "{text}");
}

#[test]
fn a_size_cut_page_continues_after_the_last_row_shown() {
    // Every odd position unreadable, so positions run ahead of row numbers.
    let entries: Vec<VariableInfo> = (0..250)
        .map(|i| {
            let mut e = entry(i * 2, &format!("N{:03}", i * 2), VariableKind::Variable, 1.0);
            e.formula = Some(Text::new(&"f".repeat(300)));
            e
        })
        .collect();
    let text = variables(&gappy(entries, 1000, 0, 500), None, 24_000).unwrap();
    assert!(text.chars().count() <= 24_000);
    let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
    let last: usize = rows.last().unwrap()[4..7].parse().unwrap();
    assert_eq!(last, (rows.len() - 1) * 2);
    let next = last + 1;
    assert!(
        text.contains(&format!(
            "More: entries {} to 1000 are not shown (this answer reached its size limit); call \
             again with offset={next}.\n",
            next + 1
        )),
        "{text}"
    );
    assert!(text.starts_with(&format!("Variable table of \"Frame.asm\" (assembly): 1000 entries; entries 1 to {next} (offset 0)\n")), "{text}");
}

#[test]
fn a_filtered_scan_of_unreadable_entries_says_so() {
    let mut read = table(vec![], 3, 0);
    if let DocumentRead::Read { data, .. } = &mut read {
        data.filter = Some(FilterScan { scanned: 3, matched: 0 });
        data.unreadable = 3;
        data.end = 0;
    }
    assert_eq!(
        variables(&read, Some("t"), 24_000).unwrap(),
        "Variable table of \"Frame.asm\" (assembly): 0 of 3 entries match \"t\".\n\
         3 entries of those searched could not be read, so their names were not matched.\n"
    );
    // Matches are paged by match number: the next offset follows the rows shown.
    let mut read = table(vec![entry(5, "T1", VariableKind::Variable, 1.0)], 9, 1);
    if let DocumentRead::Read { data, .. } = &mut read {
        data.filter = Some(FilterScan { scanned: 9, matched: 3 });
        data.unreadable = 2;
        data.end = 2;
    }
    let text = variables(&read, Some("t"), 24_000).unwrap();
    assert!(text.contains("; match 2 (offset 1)\n"), "{text}");
    assert!(
        text.contains("More: matches 3 to 3 are not shown; call again with offset=2.\n"),
        "{text}"
    );
}
