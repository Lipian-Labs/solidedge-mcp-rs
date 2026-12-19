// SPDX-License-Identifier: MIT OR Apache-2.0
//! The findings of `se_data_files`, one sentence each with its kind, from what phase two found
//! and what Solid Edge answered about the material libraries. The order is the answer's: the
//! locations, then the hole database, then the materials.

use std::time::Duration;

use super::probe::{BookOutcome, BookRead, Books, LocationLine, State};
use crate::backend::data_files::holes::{HoleFinding, MAX_EXAMPLES, Misplaced};
use crate::backend::data_files::layout::{PITCH, PITCH_CONSEQUENCE, SHEETS, UNITS_SHEET};
use crate::backend::data_files::place::Place;
use crate::backend::data_files::{LibraryRead, MaterialLibrary, MaterialsRead};
use crate::live::{MAX_NAME_CHARS, MAX_PATH_CHARS, safe_text};

/// What a finding is about, for the summary; in the summary's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Network,
    Missing,
    NotReadable,
    TimedOut,
    MissingSheet,
    SheetOrder,
    Units,
    MisplacedColumns,
    MissingColumns,
    EmptyCells,
    ThreadType,
    NoPitch,
    Workbook,
    Library,
    NoDensity,
    DensityUnread,
}

impl Kind {
    /// The kind counted `n` times, in words.
    pub(super) fn counted(self, n: usize) -> String {
        let (one, many) = match self {
            Self::Network => ("network location", "network locations"),
            Self::Missing => ("location that does not exist", "locations that do not exist"),
            Self::NotReadable => ("unreadable location", "unreadable locations"),
            Self::TimedOut => ("look that timed out", "looks that timed out"),
            Self::MissingSheet => ("missing sheet", "missing sheets"),
            Self::SheetOrder => {
                ("workbook with sheets out of order", "workbooks with sheets out of order")
            }
            Self::Units => ("bad units cell", "bad units cells"),
            Self::MisplacedColumns => {
                ("sheet with misplaced columns", "sheets with misplaced columns")
            }
            Self::ThreadType => ("sheet with bad thread types", "sheets with bad thread types"),
            Self::MissingColumns => ("sheet with missing columns", "sheets with missing columns"),
            Self::EmptyCells => ("column with empty cells", "columns with empty cells"),
            Self::NoPitch => ("sheet with sizes without pitch", "sheets with sizes without pitch"),
            Self::Workbook => ("unreadable workbook", "unreadable workbooks"),
            Self::Library => ("unreadable material library", "unreadable material libraries"),
            Self::NoDensity => (
                "library with materials without density",
                "libraries with materials without density",
            ),
            Self::DensityUnread => {
                ("library with unreadable densities", "libraries with unreadable densities")
            }
        };
        format!("{n} {}", if n == 1 { one } else { many })
    }
}

/// One finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Finding {
    pub(super) kind: Kind,
    pub(super) text: String,
}

fn finding(kind: Kind, text: String) -> Finding {
    Finding { kind, text }
}

/// `text` in double quotes, made safe to show.
pub(super) fn quoted(text: &str, max: usize) -> String {
    format!("\"{}\"", safe_text(text, max))
}

/// Up to [`MAX_EXAMPLES`] of `names`, made safe, then "and N more" for the rest of `total`.
fn listed(names: &[String], total: usize) -> String {
    let shown: Vec<String> =
        names.iter().take(MAX_EXAMPLES).map(|n| safe_text(n, MAX_NAME_CHARS)).collect();
    let rest = total.saturating_sub(shown.len());
    let mut text = shown.join(", ");
    if rest > 0 {
        text.push_str(&format!(" and {rest} more"));
    }
    text
}

/// The findings of one location: on a network drive, missing, not readable, timed out.
fn location_findings(line: &LocationLine, timeout: Duration) -> Vec<Finding> {
    let Some(path) = &line.path else { return Vec::new() };
    let named = format!("{} {}", line.label, quoted(path, MAX_PATH_CHARS));
    let mut out = Vec::new();
    if line.place == Some(Place::Network) {
        out.push(finding(
            Kind::Network,
            format!(
                "{named} is on a network drive: if the share cannot be reached Solid Edge may \
                 not start; keep this on the local disk."
            ),
        ));
    }
    match &line.state {
        State::Missing => out.push(finding(
            Kind::Missing,
            format!(
                "{named} does not exist; if Solid Edge is set to use it, restore the file or \
                 change the location."
            ),
        )),
        State::NotReadable(reason) => out.push(finding(
            Kind::NotReadable,
            format!("{named} cannot be read ({}).", safe_text(reason, MAX_NAME_CHARS)),
        )),
        State::TimedOut => out.push(finding(Kind::TimedOut, timed_out(&named, timeout))),
        State::NotSet | State::Refused(_) | State::Readable => {}
    }
    out
}

/// "X did not answer within N ms."
fn timed_out(named: &str, timeout: Duration) -> String {
    format!(
        "{named} did not answer within {} ms; it may be on a share that cannot be reached.",
        timeout.as_millis()
    )
}

/// The findings of every location.
pub(super) fn of_locations(lines: &[LocationLine], timeout: Duration) -> Vec<Finding> {
    lines.iter().flat_map(|line| location_findings(line, timeout)).collect()
}

/// "column N is headed "X" where "Y" is expected", for the first [`MAX_EXAMPLES`] of `columns`.
fn misplaced_text(book: &str, sheet: &str, columns: &[Misplaced]) -> String {
    let shown: Vec<String> = columns
        .iter()
        .take(MAX_EXAMPLES)
        .map(|m| {
            let found = quoted(&m.found, MAX_NAME_CHARS);
            format!("column {} is headed {found} where \"{}\" is expected", m.column, m.expected)
        })
        .collect();
    let rest = columns.len().saturating_sub(shown.len());
    let more = if rest > 0 { format!(" and {rest} more") } else { String::new() };
    format!(
        "{book}, sheet \"{sheet}\": {}{more}: Solid Edge reads columns by position.",
        shown.join("; ")
    )
}

/// The sentence of one workbook finding; `book` is the quoted file name.
fn hole_text(book: &str, found: &HoleFinding) -> (Kind, String) {
    match found {
        HoleFinding::MissingSheet { sheet } => {
            (Kind::MissingSheet, format!("{book}: the sheet \"{sheet}\" is missing."))
        }
        HoleFinding::SheetOrder { found } => {
            let found: Vec<String> = found.iter().map(|n| safe_text(n, MAX_NAME_CHARS)).collect();
            let text = format!(
                "{book}: the sheets are in the order {}; Solid Edge expects {}.",
                found.join(", "),
                SHEETS.join(", ")
            );
            (Kind::SheetOrder, text)
        }
        HoleFinding::BadUnits { found } => {
            let held = if found.is_empty() {
                "is empty".to_owned()
            } else {
                format!("holds {}", quoted(found, MAX_NAME_CHARS))
            };
            let text = format!(
                "{book}: cell A1 of the sheet \"{UNITS_SHEET}\" {held}; it must be inch or mm."
            );
            (Kind::Units, text)
        }
        HoleFinding::MisplacedColumns { sheet, columns } => {
            (Kind::MisplacedColumns, misplaced_text(book, sheet, columns))
        }
        HoleFinding::BadThreadType { count, examples } => {
            let text = format!(
                "{book}, sheet \"Threaded\": {count} rows have a thread type other than 1, 2 or 3: \
                 {}.",
                listed(examples, *count)
            );
            (Kind::ThreadType, text)
        }
        HoleFinding::MissingColumns { sheet, columns } => {
            let mut text =
                format!("{book}, sheet \"{sheet}\": missing columns: {}", columns.join(", "));
            if columns.contains(&PITCH) {
                text.push_str(&format!(" ({PITCH}: {PITCH_CONSEQUENCE})"));
            }
            text.push('.');
            (Kind::MissingColumns, text)
        }
        HoleFinding::EmptyCells { sheet, column, empty, rows, examples } => {
            let text = format!(
                "{book}, sheet \"{sheet}\": {empty} of {rows} rows have no \"{column}\": {}.",
                listed(examples, *empty)
            );
            (Kind::EmptyCells, text)
        }
        HoleFinding::NoPitch { empty, sizes, examples } => {
            let text = format!(
                "{book}, sheet \"Threaded\": {empty} of {sizes} standard-thread sizes have no \
                 pitch: {}; a physical thread cannot be made for them.",
                listed(examples, *empty)
            );
            (Kind::NoPitch, text)
        }
    }
}

/// The findings of one workbook.
fn book_findings(book: &BookRead, timeout: Duration) -> Vec<Finding> {
    let name = quoted(&book.name, MAX_NAME_CHARS);
    match &book.outcome {
        BookOutcome::Checked(found) => found
            .iter()
            .map(|f| {
                let (kind, text) = hole_text(&name, f);
                finding(kind, text)
            })
            .collect(),
        BookOutcome::Unreadable(reason) => vec![finding(
            Kind::Workbook,
            format!("{name} cannot be read: {}.", safe_text(reason, MAX_PATH_CHARS)),
        )],
        BookOutcome::TimedOut => vec![finding(Kind::TimedOut, timed_out(&name, timeout))],
    }
}

/// The findings of the hole database folder's workbooks.
pub(super) fn of_books(books: &Books, timeout: Duration) -> Vec<Finding> {
    let folder = "The hole database folder";
    match books {
        Books::NotListed => Vec::new(),
        Books::ListFailed(reason) => vec![finding(
            Kind::NotReadable,
            format!("{folder} cannot be listed ({}).", safe_text(reason, MAX_NAME_CHARS)),
        )],
        Books::ListTimedOut => vec![finding(Kind::TimedOut, timed_out(folder, timeout))],
        Books::Listed { books, .. } => {
            books.iter().flat_map(|book| book_findings(book, timeout)).collect()
        }
    }
}

/// The findings of one material library.
fn library_findings(library: &MaterialLibrary) -> Vec<Finding> {
    let name = format!("Material library {}", quoted(&library.name, MAX_NAME_CHARS));
    match &library.read {
        LibraryRead::Unreadable { reason } => vec![finding(
            Kind::Library,
            format!("{name} cannot be read: {}.", safe_text(reason, MAX_PATH_CHARS)),
        )],
        LibraryRead::Read { materials, without_density, unreadable } => {
            let mut out = Vec::new();
            if !without_density.is_empty() {
                let text = format!(
                    "{name}: {} of {materials} materials have no density: {}.",
                    without_density.len(),
                    listed(without_density, without_density.len())
                );
                out.push(finding(Kind::NoDensity, text));
            }
            if !unreadable.is_empty() {
                let text = format!(
                    "{name}: the density of {} materials cannot be read: {}.",
                    unreadable.len(),
                    listed(unreadable, unreadable.len())
                );
                out.push(finding(Kind::DensityUnread, text));
            }
            out
        }
    }
}

/// The findings of the material libraries.
pub(super) fn of_materials(materials: &MaterialsRead) -> Vec<Finding> {
    match materials {
        MaterialsRead::Unreadable { reason } => vec![finding(
            Kind::Library,
            format!(
                "The material libraries cannot be read: {}.",
                safe_text(reason, MAX_PATH_CHARS)
            ),
        )],
        MaterialsRead::Read { libraries } => libraries.iter().flat_map(library_findings).collect(),
    }
}

/// The summary line: the count of each kind, or "No findings."
pub(super) fn summary(findings: &[Finding]) -> String {
    let mut kinds: Vec<Kind> = findings.iter().map(|f| f.kind).collect();
    kinds.sort_unstable();
    let mut parts = Vec::new();
    let mut rest = kinds.as_slice();
    while let Some(&kind) = rest.first() {
        let n = rest.iter().take_while(|k| **k == kind).count();
        parts.push(kind.counted(n));
        rest = rest.get(n..).unwrap_or_default();
    }
    if parts.is_empty() {
        "No findings.".to_owned()
    } else {
        format!("Summary: {}.", parts.join(", "))
    }
}
