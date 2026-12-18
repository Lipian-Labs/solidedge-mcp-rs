// SPDX-License-Identifier: MIT OR Apache-2.0
//! A workbook in memory, as the hole database checks see it: its sheets in file order, each a
//! grid of cell texts from cell A1 (row 0 is the sheet's row 1). An empty cell is an empty
//! string; numbers are written as text. The reader (`xlsx`) fills it; tests build it by hand.

/// One sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sheet {
    /// Its name.
    pub name: String,
    /// Its rows from row 1, each its cells from column A.
    pub rows: Vec<Vec<String>>,
}

impl Sheet {
    /// A sheet named `name` with `rows`.
    #[must_use]
    pub fn new(name: &str, rows: Vec<Vec<String>>) -> Self {
        Self { name: name.to_owned(), rows }
    }

    /// The text of the cell at `row`, `column` (0-based), `""` when there is none.
    #[must_use]
    pub fn cell(&self, row: usize, column: usize) -> &str {
        self.rows.get(row).and_then(|cells| cells.get(column)).map_or("", String::as_str)
    }
}

/// One workbook.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workbook {
    /// Its sheets, in the order of the file.
    pub sheets: Vec<Sheet>,
}

/// Whether `text` holds anything but white space.
#[must_use]
pub fn is_filled(text: &str) -> bool {
    !text.trim().is_empty()
}

/// Whether two labels are the same: equal after trimming, ignoring case.
#[must_use]
pub fn same_label(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}
