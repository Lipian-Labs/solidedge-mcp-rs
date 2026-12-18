// SPDX-License-Identifier: MIT OR Apache-2.0
//! The text of `se_data_files`: one section per thing checked, the findings (at most `limit`
//! in full, the total always given) and a summary line.
//!
//! ```text
//! Solid Edge data files (read only; nothing was changed).
//!
//! Locations:
//! - Material table file: "\\server\share\materials.mtl" (network, ok)
//! - Reports folder: not set
//!
//! Hole database:
//! - Folder: "C:\Data\Holes" (local, ok)
//! - "Metric.xlsx": 1 finding
//!
//! Materials:
//! - "Metals": 3 materials, 1 without density
//!
//! Findings (3, all listed):
//! 1. Material table file "\\server\share\materials.mtl" is on a network drive: ...
//!
//! Summary: 1 network location, 1 sheet with missing columns, 1 library with ...
//! ```

use std::fmt::Write as _;

use super::{FINDING_LIMIT, MAX_WORKBOOKS, Plan};
use super::findings::{self, Finding, quoted};
use super::probe::{BookOutcome, Books, LocationLine, Probed, State};
use crate::backend::data_files::locations::HOLE_DATABASE_FOLDER;
use crate::backend::data_files::{LibraryRead, MaterialsRead};
use crate::live::{MAX_NAME_CHARS, MAX_PATH_CHARS, safe_text};

/// The hole section's reminder: Solid Edge reads the workbooks only when it starts (measured:
/// a lookup still answered while the workbook was locked).
const RESTART_NOTE: &str = "- Solid Edge loads the hole database when it starts: a change to a \
                            workbook takes effect only after Solid Edge is restarted.\n";

/// The first line of every answer.
const HEAD: &str = "Solid Edge data files (read only; nothing was changed).";

/// "1 thing" or "N things".
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a location line says after its label.
fn location_state(line: &LocationLine) -> String {
    let Some(path) = &line.path else {
        return match &line.state {
            State::Refused(reason) => format!("not set ({})", safe_text(reason, MAX_NAME_CHARS)),
            _ => "not set".to_owned(),
        };
    };
    let state = match &line.state {
        State::Readable => "ok".to_owned(),
        State::Missing => "missing".to_owned(),
        State::NotReadable(_) => "not readable".to_owned(),
        State::TimedOut => "timed out".to_owned(),
        State::NotSet | State::Refused(_) => "not set".to_owned(),
    };
    let place = line.place.map_or("", |p| p.word());
    format!("{} ({place}, {state})", quoted(path, MAX_PATH_CHARS))
}

/// The locations section.
fn locations_section(out: &mut String, lines: &[LocationLine]) {
    out.push_str("\nLocations:\n");
    for line in lines {
        let _ = writeln!(out, "- {}: {}", line.label, location_state(line));
    }
}

/// What one workbook line says.
fn book_state(outcome: &BookOutcome) -> String {
    match outcome {
        BookOutcome::Checked(found) if found.is_empty() => "ok".to_owned(),
        BookOutcome::Checked(found) => plural(found.len(), "finding", "findings"),
        BookOutcome::Unreadable(_) => "cannot be read".to_owned(),
        BookOutcome::TimedOut => "timed out".to_owned(),
    }
}

/// The hole database section.
fn holes_section(out: &mut String, probed: &Probed, books: &Books) {
    out.push_str("\nHole database:\n");
    let folder = probed.locations.iter().find(|l| l.constant == HOLE_DATABASE_FOLDER);
    match folder {
        Some(line) if line.path.is_some() => {
            let _ = writeln!(out, "- Folder: {}", location_state(line));
        }
        _ => out.push_str("- Folder: not set in Solid Edge; there is nothing to check.\n"),
    }
    match books {
        Books::Listed { books, more } => {
            if books.is_empty() {
                out.push_str("- No workbooks (.xlsx) in the folder.\n");
            }
            for book in books {
                let name = quoted(&book.name, MAX_NAME_CHARS);
                let _ = writeln!(out, "- {name}: {}", book_state(&book.outcome));
            }
            if *more > 0 {
                let more = plural(*more, "more workbook", "more workbooks");
                let _ = writeln!(out, "- {more} not checked (at most {MAX_WORKBOOKS} per call).");
            }
            out.push_str(RESTART_NOTE);
        }
        Books::ListFailed(_) => out.push_str("- The folder cannot be listed.\n"),
        Books::ListTimedOut => out.push_str("- Listing the folder timed out.\n"),
        Books::NotListed => {}
    }
}

/// What one library line says.
fn library_state(read: &LibraryRead) -> String {
    match read {
        LibraryRead::Unreadable { .. } => "cannot be read".to_owned(),
        LibraryRead::Read { materials: 0, .. } => "no materials".to_owned(),
        LibraryRead::Read { materials, without_density, .. } => format!(
            "{}, {} without density",
            plural(*materials, "material", "materials"),
            without_density.len()
        ),
    }
}

/// The materials section.
fn materials_section(out: &mut String, materials: Option<&MaterialsRead>) {
    out.push_str("\nMaterials:\n");
    match materials {
        Some(MaterialsRead::Read { libraries }) if libraries.is_empty() => {
            out.push_str("- No material libraries.\n");
        }
        Some(MaterialsRead::Read { libraries }) => {
            for library in libraries {
                let name = quoted(&library.name, MAX_NAME_CHARS);
                let _ = writeln!(out, "- {name}: {}", library_state(&library.read));
            }
        }
        Some(MaterialsRead::Unreadable { .. }) => out.push_str("- They cannot be read.\n"),
        None => out.push_str("- Not read.\n"),
    }
}

/// The findings section: at most `limit` in full, the total always given.
fn findings_section(out: &mut String, all: &[Finding], limit: usize) {
    if all.is_empty() {
        return;
    }
    let shown = all.len().min(limit);
    if shown == all.len() {
        let _ = writeln!(out, "\nFindings ({}, all listed):", all.len());
    } else {
        let _ = writeln!(
            out,
            "\nFindings ({}; the first {shown} listed, raise `limit` up to {} for more):",
            all.len(),
            FINDING_LIMIT.1
        );
    }
    for (at, finding) in all.iter().take(shown).enumerate() {
        let _ = writeln!(out, "{}. {}", at.saturating_add(1), finding.text);
    }
}

/// Every finding, in the answer's order.
fn all_findings(probed: &Probed, materials: Option<&MaterialsRead>, plan: Plan) -> Vec<Finding> {
    // Only the locations asked for were read: with `holes` alone, the hole folder's.
    let mut all = findings::of_locations(&probed.locations, probed.timeout);
    if let Some(books) = &probed.books {
        all.extend(findings::of_books(books, probed.timeout));
    }
    if let Some(materials) = materials.filter(|_| plan.materials()) {
        all.extend(findings::of_materials(materials));
    }
    all
}

/// The whole answer.
pub(super) fn render(probed: &Probed, materials: Option<&MaterialsRead>, plan: Plan) -> String {
    let mut out = HEAD.to_owned();
    out.push('\n');
    if plan.locations() {
        locations_section(&mut out, &probed.locations);
    }
    if let Some(books) = &probed.books {
        holes_section(&mut out, probed, books);
    }
    if plan.materials() {
        materials_section(&mut out, materials);
    }
    let all = all_findings(probed, materials, plan);
    findings_section(&mut out, &all, plan.limit);
    out.push('\n');
    out.push_str(&findings::summary(&all));
    out.push('\n');
    out
}
