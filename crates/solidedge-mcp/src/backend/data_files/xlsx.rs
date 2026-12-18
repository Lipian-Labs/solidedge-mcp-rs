// SPDX-License-Identifier: MIT OR Apache-2.0
//! The thin adapter from an `.xlsx` file to a [`Workbook`], over the `calamine` crate (MIT, pure
//! Rust, read-only). The only file that uses `calamine`.
//!
//! `worksheet_range` answers the used range, which need not start at A1, so each sheet is laid out
//! again from A1 with the range's start ([`Range::start`]): leading empty rows and columns are
//! put back, and the checks see row 1 as row 1.

use std::path::Path;

use calamine::{Data, Range, Reader, Xlsx, open_workbook};

use super::workbook::{Sheet, Workbook};

/// The text of one cell: empty for an empty cell, numbers and other values as text.
fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(text) => text.clone(),
        Data::Float(number) => number.to_string(),
        Data::Int(number) => number.to_string(),
        Data::Bool(value) => value.to_string(),
        other => other.to_string(),
    }
}

/// `range` as rows from A1.
fn rows_from_a1(range: &Range<Data>) -> Vec<Vec<String>> {
    let (top, left) = range.start().unwrap_or((0, 0));
    let top = usize::try_from(top).unwrap_or(0);
    let left = usize::try_from(left).unwrap_or(0);
    let mut rows: Vec<Vec<String>> = vec![Vec::new(); top];
    for cells in range.rows() {
        let mut row = vec![String::new(); left];
        row.extend(cells.iter().map(cell_text));
        rows.push(row);
    }
    rows
}

/// The workbook at `path`, every sheet read.
///
/// # Errors
///
/// The reason, as a phrase, when the file cannot be opened as a workbook or a sheet cannot be
/// read.
pub(super) fn read_workbook(path: &Path) -> Result<Workbook, String> {
    let mut book: Xlsx<_> =
        open_workbook(path).map_err(|e| format!("it cannot be opened as a workbook ({e})"))?;
    let mut sheets = Vec::new();
    for name in book.sheet_names() {
        let range = book
            .worksheet_range(&name)
            .map_err(|e| format!("its sheet \"{name}\" cannot be read ({e})"))?;
        sheets.push(Sheet { rows: rows_from_a1(&range), name });
    }
    Ok(Workbook { sheets })
}
