// SPDX-License-Identifier: MIT OR Apache-2.0
//! The checks of one hole database workbook against [`layout`](super::layout): missing or
//! misordered sheets, the units cell, missing columns by name, and rows with content that leave a
//! required cell empty. Pure: the workbook comes in memory ([`Workbook`]).
//!
//! A row counts when any of its cells holds something; rows that are entirely empty (trailing
//! rows are normal) are skipped. Sheets the layout does not know are ignored.

use super::layout::{
    DATA_SHEETS, DataSheet, PITCH, SHEETS, SIZE, THREADED_SHEET, UNITS, UNITS_SHEET,
};
use super::workbook::{Sheet, Workbook, is_filled, same_label};

/// The most size texts a finding lists.
pub const MAX_EXAMPLES: usize = 10;

/// One thing wrong with a workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoleFinding {
    /// A sheet of the layout is not there.
    MissingSheet {
        /// Its name.
        sheet: &'static str,
    },
    /// The sheets of the layout are there in another order.
    SheetOrder {
        /// Their names in the workbook's order (the layout's sheets only).
        found: Vec<String>,
    },
    /// Cell A1 of `Units` is not `inch` or `mm`.
    BadUnits {
        /// What it holds, trimmed.
        found: String,
    },
    /// Columns of the layout are missing from a data sheet's header.
    MissingColumns {
        /// The sheet.
        sheet: &'static str,
        /// The columns, in the layout's order.
        columns: Vec<&'static str>,
    },
    /// Rows of a data sheet leave a required cell empty.
    EmptyCells {
        /// The sheet.
        sheet: &'static str,
        /// The column.
        column: &'static str,
        /// How many rows leave it empty.
        empty: usize,
        /// How many rows have content.
        rows: usize,
        /// The size texts (or "row N" without a size) of the first of them.
        examples: Vec<String>,
    },
    /// Sizes of `Threaded` have no pitch.
    NoPitch {
        /// How many.
        empty: usize,
        /// How many sizes there are.
        sizes: usize,
        /// The size texts of the first of them.
        examples: Vec<String>,
    },
}

/// Every finding of `book`, sheets first, then units, then each data sheet in layout order.
#[must_use]
pub fn check_workbook(book: &Workbook) -> Vec<HoleFinding> {
    let mut findings = sheet_findings(book);
    if let Some(units) = find_sheet(book, UNITS_SHEET) {
        let found = units.cell(0, 0).trim();
        if !UNITS.iter().any(|u| same_label(u, found)) {
            findings.push(HoleFinding::BadUnits { found: found.to_owned() });
        }
    }
    for layout in &DATA_SHEETS {
        if let Some(sheet) = find_sheet(book, layout.name) {
            findings.extend(data_sheet_findings(layout, sheet));
        }
    }
    findings
}

/// The sheet of `book` named `name` (trimmed, ignoring case).
fn find_sheet<'a>(book: &'a Workbook, name: &str) -> Option<&'a Sheet> {
    book.sheets.iter().find(|sheet| same_label(&sheet.name, name))
}

/// Missing sheets, then the order of those present.
fn sheet_findings(book: &Workbook) -> Vec<HoleFinding> {
    let mut findings: Vec<HoleFinding> = SHEETS
        .iter()
        .copied()
        .filter(|name| find_sheet(book, name).is_none())
        .map(|sheet| HoleFinding::MissingSheet { sheet })
        .collect();
    let present: Vec<(usize, &str)> = book
        .sheets
        .iter()
        .filter_map(|sheet| {
            SHEETS.iter().position(|n| same_label(n, &sheet.name)).map(|at| (at, sheet.name.as_str()))
        })
        .collect();
    let in_order = present.windows(2).all(|pair| match pair {
        [(a, _), (b, _)] => a < b,
        _ => true,
    });
    if !in_order {
        let found = present.iter().map(|(_, name)| (*name).to_owned()).collect();
        findings.push(HoleFinding::SheetOrder { found });
    }
    findings
}

/// The header of `sheet`: the column of each label, the first one when a label repeats.
fn column_of(sheet: &Sheet, label: &str) -> Option<usize> {
    sheet.rows.first()?.iter().position(|cell| same_label(cell, label))
}

/// The rows below the header that hold anything, with their 0-based row numbers.
fn content_rows(sheet: &Sheet) -> Vec<(usize, &[String])> {
    sheet
        .rows
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, cells)| cells.iter().any(|cell| is_filled(cell)))
        .map(|(at, cells)| (at, cells.as_slice()))
        .collect()
}

/// What names a row in a finding: its size text, or "row N" (1-based) without one.
fn row_name(cells: &[String], size: Option<usize>, at: usize) -> String {
    match size.and_then(|column| cells.get(column)).map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(text) => text.to_owned(),
        None => format!("row {}", at.saturating_add(1)),
    }
}

/// How many `rows` leave `column` empty, and the names of the first [`MAX_EXAMPLES`].
fn empties(rows: &[(usize, &[String])], column: usize, size: Option<usize>) -> (usize, Vec<String>) {
    let mut count = 0usize;
    let mut examples = Vec::new();
    for (at, cells) in rows {
        if is_filled(cells.get(column).map_or("", String::as_str)) {
            continue;
        }
        count = count.saturating_add(1);
        if examples.len() < MAX_EXAMPLES {
            examples.push(row_name(cells, size, *at));
        }
    }
    (count, examples)
}

/// The findings of one data sheet: missing columns, then empty required cells, then pitch.
fn data_sheet_findings(layout: &DataSheet, sheet: &Sheet) -> Vec<HoleFinding> {
    let mut findings = Vec::new();
    let columns: Vec<&'static str> =
        layout.columns.iter().copied().filter(|c| column_of(sheet, c).is_none()).collect();
    if !columns.is_empty() {
        findings.push(HoleFinding::MissingColumns { sheet: layout.name, columns });
    }
    let rows = content_rows(sheet);
    let size = column_of(sheet, SIZE);
    for &column in layout.required {
        let Some(at) = column_of(sheet, column) else { continue };
        let (empty, examples) = empties(&rows, at, size);
        if empty > 0 {
            findings.push(HoleFinding::EmptyCells {
                sheet: layout.name,
                column,
                empty,
                rows: rows.len(),
                examples,
            });
        }
    }
    if layout.name == THREADED_SHEET
        && let Some(at) = column_of(sheet, PITCH)
    {
        let (empty, examples) = empties(&rows, at, size);
        if empty > 0 {
            findings.push(HoleFinding::NoPitch { empty, sizes: rows.len(), examples });
        }
    }
    findings
}

/// The workbooks of a hole database folder among the names in it: `.xlsx` files (any case),
/// not Excel's lock files (`~$...`), sorted ignoring case.
#[must_use]
pub fn workbook_names(names: &[String]) -> Vec<String> {
    let mut found: Vec<String> = names
        .iter()
        .filter(|name| !name.starts_with("~$"))
        .filter(|name| name.to_lowercase().ends_with(".xlsx"))
        .cloned()
        .collect();
    found.sort_by_key(|name| name.to_lowercase());
    found
}
