// SPDX-License-Identifier: MIT OR Apache-2.0
//! One data sheet's checks. Solid Edge reads the columns by position, so column i of the sheet
//! is the layout's column i, whatever its header says; every lookup below uses that position.
//!
//! - The header is as wide as its last non-empty cell. Fewer columns than the layout: the
//!   absent last ones are named (a missing `Pitch` is this case). Extra columns after the layout
//!   are no finding.
//! - A header is taken for the expected column when, compared on lowercase ASCII letters and
//!   digits only, either is a prefix of the other or they differ by two neighbouring letters
//!   swapped. The standard workbooks spell headers differently (a full stop for a comma,
//!   `Internal Minor` for `Internal Minor Diameter`, `End Chamfe rOffset`); only a header that
//!   is clearly another column is a finding.
//! - `Threaded`: the thread type (column 1) is 1 for standard threads, 2 and 3 for pipe threads.
//!   `Nominal Diameter` and `Pitch` are required for standard threads only; pipe threads need
//!   only thread type, sub type and size. Any other thread type is a finding of its own.

use super::{HoleFinding, MAX_EXAMPLES, Misplaced};
use crate::backend::data_files::layout::{
    DataSheet, PITCH, SIZE, STANDARD_ONLY, STANDARD_THREAD, THREAD_TYPE, THREAD_TYPES,
    THREADED_SHEET,
};
use crate::backend::data_files::workbook::{Sheet, is_filled};

/// A content row: its 0-based row number and its cells.
type Row<'a> = (usize, &'a [String]);

/// `text` in lowercase with only its ASCII letters and digits.
fn normalised(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Whether `a` and `b` are equal but for two neighbouring characters swapped.
fn one_swap(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let diffs: Vec<usize> =
        a.iter().zip(b).enumerate().filter(|(_, (x, y))| x != y).map(|(at, _)| at).collect();
    match diffs.as_slice() {
        [i, j] if j.checked_sub(*i) == Some(1) => {
            a.get(*i) == b.get(*j) && a.get(*j) == b.get(*i)
        }
        _ => false,
    }
}

/// Whether the header `found` is taken for the layout column `expected`.
pub(super) fn same_column(found: &str, expected: &str) -> bool {
    let (a, b) = (normalised(found), normalised(expected));
    !a.is_empty() && (a.starts_with(&b) || b.starts_with(&a) || one_swap(&a, &b))
}

/// How many columns the header row has: up to its last non-empty cell.
fn header_width(sheet: &Sheet) -> usize {
    let Some(header) = sheet.rows.first() else { return 0 };
    header.iter().rposition(|cell| is_filled(cell)).map_or(0, |at| at.saturating_add(1))
}

/// Headers that are other columns, then the layout columns absent at the end.
fn header_findings(layout: &DataSheet, sheet: &Sheet, width: usize) -> Vec<HoleFinding> {
    let mut findings = Vec::new();
    let columns: Vec<Misplaced> = layout
        .columns
        .iter()
        .enumerate()
        .take(width)
        .filter(|(at, expected)| !same_column(sheet.cell(0, *at), expected))
        .map(|(at, &expected)| Misplaced {
            column: at.saturating_add(1),
            found: sheet.cell(0, at).trim().to_owned(),
            expected,
        })
        .collect();
    if !columns.is_empty() {
        findings.push(HoleFinding::MisplacedColumns { sheet: layout.name, columns });
    }
    let absent: Vec<&'static str> = layout.columns.iter().copied().skip(width).collect();
    if !absent.is_empty() {
        findings.push(HoleFinding::MissingColumns { sheet: layout.name, columns: absent });
    }
    findings
}

/// The rows below the header that hold anything.
fn content_rows(sheet: &Sheet) -> Vec<Row<'_>> {
    sheet
        .rows
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, cells)| cells.iter().any(|cell| is_filled(cell)))
        .map(|(at, cells)| (at, cells.as_slice()))
        .collect()
}

/// One data sheet as the checks see it.
struct View<'a> {
    layout: &'a DataSheet,
    /// How many columns its header has.
    width: usize,
}

impl View<'_> {
    /// The position of the layout column `name`, when the header reaches it.
    fn at(&self, name: &str) -> Option<usize> {
        self.layout.columns.iter().position(|c| *c == name).filter(|at| *at < self.width)
    }

    /// What names a row in a finding: its size text, or "row N" (1-based) without one.
    fn row_name(&self, (at, cells): Row<'_>) -> String {
        let size = self.at(SIZE).and_then(|column| cells.get(column)).map(|s| s.trim());
        match size.filter(|s| !s.is_empty()) {
            Some(text) => text.to_owned(),
            None => format!("row {}", at.saturating_add(1)),
        }
    }

    /// The names of `rows` that `pick`, how many, and the first [`MAX_EXAMPLES`] names.
    fn picked(&self, rows: &[Row<'_>], pick: impl Fn(&[String]) -> bool) -> (usize, Vec<String>) {
        let picked: Vec<Row<'_>> = rows.iter().copied().filter(|(_, cells)| pick(*cells)).collect();
        let names = picked.iter().take(MAX_EXAMPLES).map(|row| self.row_name(*row)).collect();
        (picked.len(), names)
    }

    /// The rows of `rows` that leave `column` empty, or nothing when the header lacks it.
    fn empties(&self, column: &str, rows: &[Row<'_>]) -> Option<(usize, Vec<String>)> {
        let at = self.at(column)?;
        Some(self.picked(rows, |cells| !is_filled(cells.get(at).map_or("", String::as_str))))
    }

    /// The finding of `rows` that leave `column` empty, if any do.
    fn empty_cells(&self, column: &'static str, rows: &[Row<'_>]) -> Option<HoleFinding> {
        let (empty, examples) = self.empties(column, rows).filter(|(n, _)| *n > 0)?;
        let sheet = self.layout.name;
        Some(HoleFinding::EmptyCells { sheet, column, empty, rows: rows.len(), examples })
    }
}

/// The thread type of a row, when it is a small whole number (`1`, or `1.0` as a number cell
/// may read).
fn thread_type(cells: &[String], at: usize) -> Option<u8> {
    let text = cells.get(at)?.trim();
    text.strip_suffix(".0").unwrap_or(text).parse::<u8>().ok()
}

/// The `Threaded` checks that depend on the thread type.
fn threaded_findings(view: &View<'_>, rows: &[Row<'_>]) -> Vec<HoleFinding> {
    let Some(kind_at) = view.at(THREAD_TYPE) else { return Vec::new() };
    let mut findings = Vec::new();
    let odd = |cells: &[String]| {
        is_filled(cells.get(kind_at).map_or("", String::as_str))
            && !thread_type(cells, kind_at).is_some_and(|kind| THREAD_TYPES.contains(&kind))
    };
    let (count, examples) = view.picked(rows, odd);
    if count > 0 {
        findings.push(HoleFinding::BadThreadType { count, examples });
    }
    let standard: Vec<Row<'_>> = rows
        .iter()
        .copied()
        .filter(|(_, cells)| thread_type(cells, kind_at) == Some(STANDARD_THREAD))
        .collect();
    findings.extend(STANDARD_ONLY.iter().filter_map(|&column| view.empty_cells(column, &standard)));
    if let Some((empty, examples)) = view.empties(PITCH, &standard).filter(|(n, _)| *n > 0) {
        findings.push(HoleFinding::NoPitch { empty, sizes: standard.len(), examples });
    }
    findings
}

/// The findings of one data sheet: its header, then empty required cells, then for `Threaded`
/// the thread types, standard-thread cells and pitch.
pub(super) fn data_sheet_findings(layout: &DataSheet, sheet: &Sheet) -> Vec<HoleFinding> {
    let width = header_width(sheet);
    let mut findings = header_findings(layout, sheet, width);
    let view = View { layout, width };
    let rows = content_rows(sheet);
    findings.extend(layout.required.iter().filter_map(|&column| view.empty_cells(column, &rows)));
    if layout.name == THREADED_SHEET {
        findings.extend(threaded_findings(&view, &rows));
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::same_column;

    #[test]
    fn spelling_variants_are_the_same_column_and_other_columns_are_not() {
        for (found, expected) in [
            (
                "Thread Type - Standard(1). Straight(2) or Tapered(3)",
                "Thread Type - Standard(1), Straight(2) or Tapered(3)",
            ),
            ("Internal Minor", "Internal Minor Diameter"),
            ("External Minor", "External Minor Diameter"),
            ("CounterboreDiameter", "Counterbore Diameter"),
            ("End Chamfe rOffset", "End Chamfer Offset"),
            ("End Chamfre Offset", "End Chamfer Offset"),
            (" size ", "Size"),
        ] {
            assert!(same_column(found, expected), "{found:?} for {expected:?}");
        }
        for (found, expected) in [
            ("Hole Diameter", "Fit"),
            ("Hole Depth", "Hole Diameter"),
            ("", "Size"),
            ("Start Chamfer Angle", "Start Chamfer Offset"),
        ] {
            assert!(!same_column(found, expected), "{found:?} for {expected:?}");
        }
    }
}
