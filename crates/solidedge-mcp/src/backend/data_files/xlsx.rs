// SPDX-License-Identifier: MIT OR Apache-2.0
//! The thin adapter from an `.xlsx` file to a [`Workbook`], over the `calamine` crate (MIT, pure
//! Rust, read-only). The only file that uses `calamine`.
//!
//! `worksheet_range` answers the used range, which need not start at A1, so each sheet is laid out
//! again from A1 with the range's start ([`Range::start`]): leading empty rows and columns are
//! put back, and the checks see row 1 as row 1.
//!
//! # Limits
//!
//! Padding a sheet back to A1 could turn a small file into a huge grid (one cell far down and to
//! the right), so a file over [`MAX_FILE_BYTES`], more than [`MAX_SHEETS`] sheets, or a sheet
//! that would reach past [`MAX_ROWS`] rows or [`MAX_COLUMNS`] columns from A1 is refused with the
//! reason. A hole database workbook is far below each.

use std::path::Path;

use calamine::{Data, Range, Reader, Xlsx, open_workbook};

use super::workbook::{Sheet, Workbook};

/// The largest workbook file read (20 MiB).
const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
/// The most sheets read from one workbook.
const MAX_SHEETS: usize = 32;
/// The most rows of one sheet, counted from row 1.
const MAX_ROWS: usize = 20_000;
/// The most columns of one sheet, counted from column A.
const MAX_COLUMNS: usize = 256;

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

/// Whether a used range starting at row `top`, column `left` (0-based) and `height` rows by
/// `width` columns fits [`MAX_ROWS`] and [`MAX_COLUMNS`] once laid out from A1; the reason when
/// it does not.
fn fits_from_a1(
    (top, left): (usize, usize),
    (height, width): (usize, usize),
) -> Result<(), String> {
    if top.saturating_add(height) > MAX_ROWS || left.saturating_add(width) > MAX_COLUMNS {
        return Err(format!("it reaches past {MAX_ROWS} rows or {MAX_COLUMNS} columns from A1"));
    }
    Ok(())
}

/// `range` as rows from A1.
fn rows_from_a1(range: &Range<Data>) -> Result<Vec<Vec<String>>, String> {
    let (top, left) = range.start().unwrap_or((0, 0));
    let top = usize::try_from(top).unwrap_or(usize::MAX);
    let left = usize::try_from(left).unwrap_or(usize::MAX);
    fits_from_a1((top, left), range.get_size())?;
    let mut rows: Vec<Vec<String>> = vec![Vec::new(); top];
    for cells in range.rows() {
        let mut row = vec![String::new(); left];
        row.extend(cells.iter().map(cell_text));
        rows.push(row);
    }
    Ok(rows)
}

/// The workbook at `path`, every sheet read.
///
/// # Errors
///
/// The reason, as a phrase, when the file is too large or cannot be opened as a workbook, has
/// too many sheets, or a sheet cannot be read or is too large.
pub(super) fn read_workbook(path: &Path) -> Result<Workbook, String> {
    let bytes = std::fs::metadata(path).map_err(|e| format!("it cannot be read ({e})"))?.len();
    if bytes > MAX_FILE_BYTES {
        return Err(format!("it is {bytes} bytes, over the {MAX_FILE_BYTES}-byte limit"));
    }
    let mut book: Xlsx<_> =
        open_workbook(path).map_err(|e| format!("it cannot be opened as a workbook ({e})"))?;
    let names = book.sheet_names();
    if names.len() > MAX_SHEETS {
        return Err(format!("it has {} sheets, over the limit of {MAX_SHEETS}", names.len()));
    }
    let mut sheets = Vec::new();
    for name in names {
        let range = book
            .worksheet_range(&name)
            .map_err(|e| format!("its sheet \"{name}\" cannot be read ({e})"))?;
        let rows = rows_from_a1(&range)
            .map_err(|reason| format!("its sheet \"{name}\" is not read: {reason}"))?;
        sheets.push(Sheet { rows, name });
    }
    Ok(Workbook { sheets })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_fits_up_to_the_limits_from_a1_and_not_past_them() {
        assert_eq!(fits_from_a1((0, 0), (MAX_ROWS, MAX_COLUMNS)), Ok(()));
        assert_eq!(fits_from_a1((9, 3), (100, 22)), Ok(()));
        assert!(fits_from_a1((1, 0), (MAX_ROWS, 1)).is_err());
        assert!(fits_from_a1((0, 1), (1, MAX_COLUMNS)).is_err());
        assert!(fits_from_a1((usize::MAX, 0), (1, 1)).is_err(), "no overflow");
        assert!(fits_from_a1((0, usize::MAX), (1, 1)).is_err());
        let reason = fits_from_a1((MAX_ROWS, 0), (1, 1)).unwrap_err();
        assert!(reason.contains("20000 rows or 256 columns from A1"), "{reason}");
    }
}
