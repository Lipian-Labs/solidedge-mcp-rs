// SPDX-License-Identifier: MIT OR Apache-2.0
//! The checks of one hole database workbook against [`layout`](super::layout): missing or
//! misordered sheets, the units cell, and per data sheet its columns (by position, as Solid Edge
//! reads them) and rows that leave a required cell empty (`columns`). Pure: the workbook comes
//! in memory ([`Workbook`]).
//!
//! A row counts when any of its cells holds something; rows that are entirely empty (trailing
//! rows are normal) are skipped. Sheets the layout does not know are ignored.

use super::layout::{DATA_SHEETS, SHEETS, UNITS, UNITS_SHEET};
use super::workbook::{Sheet, Workbook, same_label};

mod columns;

/// The most size texts (or misplaced columns) a finding lists.
pub const MAX_EXAMPLES: usize = 10;

/// A header that is clearly another column than the one the layout expects there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misplaced {
    /// Its position, 1-based (column A is 1).
    pub column: usize,
    /// The header found there, trimmed.
    pub found: String,
    /// The column the layout expects there.
    pub expected: &'static str,
}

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
    /// Headers of a data sheet name other columns than the layout expects at their positions
    /// (a column deleted or moved shifts the ones after it).
    MisplacedColumns {
        /// The sheet.
        sheet: &'static str,
        /// Each such header, in order.
        columns: Vec<Misplaced>,
    },
    /// The header of a data sheet has fewer columns than the layout: the last ones are absent.
    MissingColumns {
        /// The sheet.
        sheet: &'static str,
        /// The absent columns, in the layout's order.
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
        /// How many rows must fill it.
        rows: usize,
        /// The size texts (or "row N" without a size) of the first of them.
        examples: Vec<String>,
    },
    /// Rows of `Threaded` have a thread type other than 1, 2 or 3.
    BadThreadType {
        /// How many.
        count: usize,
        /// The size texts (or "row N") of the first of them.
        examples: Vec<String>,
    },
    /// Standard-thread sizes of `Threaded` have no pitch.
    NoPitch {
        /// How many.
        empty: usize,
        /// How many standard-thread sizes there are.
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
            findings.extend(columns::data_sheet_findings(layout, sheet));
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
            let at = SHEETS.iter().position(|n| same_label(n, &sheet.name))?;
            Some((at, sheet.name.as_str()))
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
