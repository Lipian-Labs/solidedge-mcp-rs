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
         1 entry could not be read.\n"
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
