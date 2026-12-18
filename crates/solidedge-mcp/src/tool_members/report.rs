// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`render`]: a [`Scan`] as Markdown, laid out as the coverage report is: the index's version
//! and build date, then one table per tool with a row per type it drives. Counts and the names
//! of tools and types only, unless the names of the missing members are asked for (for local
//! use: the committed report holds counts only).

use super::scan::{Scan, ToolCounts, TypeCounts};
use crate::coverage::table;

/// How many counts a type's row has.
const COUNTS: usize = 5;

/// The column heads of a tool's table: the type, then its counts.
const HEADER: [&str; 6] = ["Type", "Members", "Used", "Offered", "Not applicable", "Missing"];

/// The counts of `counts` in the order of [`HEADER`] after the type.
fn columns(counts: &TypeCounts) -> [usize; COUNTS] {
    [counts.members, counts.used, counts.offered, counts.not_applicable, counts.missing.len()]
}

/// The first cell of a type's row.
fn type_cell(counts: &TypeCounts) -> String {
    if counts.in_index {
        format!("`{}`", counts.type_name)
    } else {
        format!("`{}` (not in the index)", counts.type_name)
    }
}

/// A row: a label and counts.
fn row(label: String, counts: [usize; COUNTS]) -> Vec<String> {
    let mut cells = vec![label];
    cells.extend(counts.iter().map(ToString::to_string));
    cells
}

/// The sums of every type's counts, column by column.
fn sums(types: &[TypeCounts]) -> [usize; COUNTS] {
    let mut sums = [0_usize; COUNTS];
    for counts in types {
        for (sum, n) in sums.iter_mut().zip(columns(counts)) {
            *sum = sum.saturating_add(n);
        }
    }
    sums
}

/// The list of the missing members of each type that has some.
fn missing_names(types: &[TypeCounts]) -> Vec<String> {
    let lines: Vec<String> = types
        .iter()
        .filter(|counts| !counts.missing.is_empty())
        .map(|counts| {
            let names: Vec<String> = counts.missing.iter().map(|n| format!("`{n}`")).collect();
            format!("- `{}`: {}", counts.type_name, names.join(", "))
        })
        .collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let mut out = vec![String::new(), "Missing members:".to_owned(), String::new()];
    out.extend(lines);
    out
}

/// The section of one tool: its table and, when `names` is set, its missing members.
fn tool_section(tool: &ToolCounts, names: bool) -> Vec<String> {
    let mut rows: Vec<Vec<String>> =
        tool.types.iter().map(|counts| row(type_cell(counts), columns(counts))).collect();
    rows.push(row("All types".to_owned(), sums(&tool.types)));
    let mut out = vec![format!("## `{}`", tool.tool), String::new()];
    out.extend(table(&HEADER, &rows));
    if names {
        out.extend(missing_names(&tool.types));
    }
    out
}

/// The paragraph under the index line.
fn intro(names: bool) -> String {
    let scope = if names {
        "with the names of the missing members, for local use only"
    } else {
        "counts only"
    };
    format!(
        "For each modeling tool, the API types it drives and how many of their members the tool \
         uses itself, offers as a tool option, leaves out as not applicable, or does not list yet \
         (missing). Made by `solidedge-mcp tool-members`; {scope}."
    )
}

/// The report of `scan` as Markdown, ending with a line break; with the names of the missing
/// members when `names` is set.
#[must_use]
pub fn render(scan: &Scan, names: bool) -> String {
    let mut lines = vec![
        "# Members of the types the tools drive".to_owned(),
        String::new(),
        scan.provenance.line(),
        String::new(),
        intro(names),
        String::new(),
    ];
    for tool in &scan.tools {
        lines.extend(tool_section(tool, names));
        lines.push(String::new());
    }
    if !scan.problems.is_empty() {
        lines.push(format!(
            "Not counted: {} manifest entries that the index does not have or that are listed \
             twice.",
            scan.problems.len()
        ));
    }
    let mut text = lines.join("\n").trim_end().to_owned();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
