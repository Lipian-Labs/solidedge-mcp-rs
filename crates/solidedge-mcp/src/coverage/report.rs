// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`render`]: a [`Tally`] as Markdown. Every word comes from this file except the library
//! names and the index's version and build date; no type or member name is ever written.

use super::tally::{Counts, MODES, Tally};
use super::verdict::{ParamReason, Refusal, Verdict};

/// Digits per group in a number with thousands separators.
const DIGITS_PER_GROUP: usize = 3;
/// A share is computed in tenths of a percent.
const TENTHS_PER_WHOLE: u64 = 1000;
/// Tenths in one percent.
const TENTHS_PER_PERCENT: u64 = 10;
/// Halving the whole rounds a share to the nearest tenth.
const HALF: u64 = 2;

/// The totals rows, in the order the check looks: a label and the verdict counted, `None` for
/// every parameter refusal together.
const TOTAL_ROWS: [(&str, Option<Verdict>); 10] = [
    ("Reachable by `se_get`", Some(Verdict::Get)),
    ("Reachable by `se_call` (full mode)", Some(Verdict::Call)),
    ("Refused: only in the help, no signature", Some(Verdict::Refused(Refusal::HelpOnly))),
    ("Refused: restricted", Some(Verdict::Refused(Refusal::Restricted))),
    ("Refused: event", Some(Verdict::Refused(Refusal::Event))),
    ("Refused: write-only property", Some(Verdict::Refused(Refusal::WriteOnly))),
    ("Refused: variable arguments", Some(Verdict::Refused(Refusal::VariableArguments))),
    ("Refused: by-reference output parameter", Some(Verdict::Refused(Refusal::ByReference))),
    ("Refused: a parameter type that cannot be passed", None),
    ("Refused: denied by name in every mode", Some(Verdict::Refused(Refusal::Denied))),
];
/// The row of refusals no other row holds, shown only when there are some.
const OTHER_ROW: &str = "Refused: other (none expected)";

/// The parameter rows: label and reason.
const PARAMETER_ROWS: [(&str, ParamReason); 4] = [
    ("Array of objects", ParamReason::ArrayOfObjects),
    ("Record or unknown named type", ParamReason::NamedType),
    ("Date, currency or decimal", ParamReason::DateLike),
    ("Other", ParamReason::Other),
];

/// `n` with a comma between groups of three digits.
#[must_use]
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        let left = digits.len().saturating_sub(i);
        if i > 0 && left.checked_rem(DIGITS_PER_GROUP) == Some(0) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `part` as a percentage of `whole`, with one decimal; `0.0%` of nothing.
#[must_use]
pub fn percent(part: u64, whole: u64) -> String {
    let half = whole.checked_div(HALF).unwrap_or(0);
    let scaled = part.saturating_mul(TENTHS_PER_WHOLE).saturating_add(half);
    let tenths = scaled.checked_div(whole).unwrap_or(0);
    let units = tenths.checked_div(TENTHS_PER_PERCENT).unwrap_or(0);
    let tenth = tenths.checked_rem(TENTHS_PER_PERCENT).unwrap_or(0);
    format!("{units}.{tenth}%")
}

/// A Markdown table: the first column left-aligned, the others right-aligned.
fn table(header: &[&str], rows: &[Vec<String>]) -> Vec<String> {
    let align: Vec<&str> =
        header.iter().enumerate().map(|(i, _)| if i == 0 { "---" } else { "---:" }).collect();
    let line = |cells: &[String]| format!("| {} |", cells.join(" | "));
    let mut out = vec![line(&header.iter().map(|h| (*h).to_owned()).collect::<Vec<_>>())];
    out.push(format!("| {} |", align.join(" | ")));
    out.extend(rows.iter().map(|row| line(row)));
    out
}

/// A row of a label, a count and its share of `whole`.
fn share_row(label: &str, count: u64, whole: u64) -> Vec<String> {
    vec![label.to_owned(), thousands(count), percent(count, whole)]
}

/// The line under the title: the index's version and build date.
fn provenance_line(tally: &Tally) -> String {
    let p = &tally.provenance;
    match (&p.solid_edge_version, &p.built_on) {
        (Some(version), Some(date)) => format!("Index: Solid Edge {version}, built {date}."),
        (Some(version), None) => format!("Index: Solid Edge {version}."),
        (None, Some(date)) => format!("Index built {date}."),
        (None, None) => "The index records no version or build date.".to_owned(),
    }
}

/// The totals table and the line on writable properties.
fn totals(tally: &Tally) -> Vec<String> {
    let counts = &tally.totals;
    let all = counts.total();
    let count = |verdict: Option<Verdict>| verdict.map_or(counts.parameters(), |v| counts.get(v));
    let mut rows: Vec<Vec<String>> =
        TOTAL_ROWS.iter().map(|(label, v)| share_row(label, count(*v), all)).collect();
    let other = counts.get(Verdict::Refused(Refusal::Other));
    if other > 0 {
        rows.push(share_row(OTHER_ROW, other, all));
    }
    rows.push(share_row("All members", all, all));
    let mut out = vec!["## Totals".to_owned(), String::new()];
    out.extend(table(&["Verdict", "Members", "Share"], &rows));
    out.push(String::new());
    out.push(format!(
        "Properties that can be written: {}. No tool writes properties; the readable ones count \
         as reachable by `se_get` above.",
        thousands(tally.writable_properties)
    ));
    out
}

/// The table of methods `se_call` runs in each mode.
fn modes(tally: &Tally) -> Vec<String> {
    let reachable = tally.totals.get(Verdict::Call);
    let rows: Vec<Vec<String>> = MODES
        .iter()
        .map(|mode| share_row(mode.as_str(), tally.call_modes.get(*mode), reachable))
        .collect();
    let mut out = vec!["## Methods `se_call` runs, by mode".to_owned(), String::new()];
    out.extend(table(&["Mode", "Methods", "Share of reachable methods"], &rows));
    out
}

/// The table of parameter refusals by reason.
fn parameters(counts: &Counts) -> Vec<String> {
    let all = counts.total();
    let mut rows: Vec<Vec<String>> = PARAMETER_ROWS
        .iter()
        .map(|(label, reason)| share_row(label, counts.parameter(*reason), all))
        .collect();
    rows.push(share_row("All parameter refusals", counts.parameters(), all));
    let mut out = vec!["## Parameter types that cannot be passed".to_owned(), String::new()];
    out.extend(table(&["Reason", "Members", "Share of all members"], &rows));
    out
}

/// The table per library, the largest first.
fn libraries(tally: &Tally) -> Vec<String> {
    let mut libraries: Vec<(&String, &Counts)> = tally.libraries.iter().collect();
    libraries.sort_by(|a, b| b.1.total().cmp(&a.1.total()).then_with(|| a.0.cmp(b.0)));
    let rows: Vec<Vec<String>> = libraries
        .iter()
        .map(|(name, c)| {
            let counts = [c.total(), c.get(Verdict::Get), c.get(Verdict::Call), c.refused()];
            let mut row = vec![(*name).clone()];
            row.extend(counts.iter().map(|n| thousands(*n)));
            row
        })
        .collect();
    let mut out = vec!["## By library".to_owned(), String::new()];
    out.extend(table(&["Library", "Members", "`se_get`", "`se_call`", "Refused"], &rows));
    out
}

/// The line on what the report does not count.
fn not_counted(tally: &Tally) -> String {
    let s = &tally.skipped;
    format!(
        "Not counted: {} members of {} interfaces that are not dispatchable (no dispinterface \
         and not dual), and {} help pages of members of types the signatures do not have.",
        thousands(s.plain_members),
        thousands(s.plain_interfaces),
        thousands(s.help_only_elsewhere)
    )
}

/// The report of `tally` as Markdown, ending with a line break.
#[must_use]
pub fn render(tally: &Tally) -> String {
    let mut lines = vec![
        "# Coverage of the generic tools".to_owned(),
        String::new(),
        provenance_line(tally),
        String::new(),
        "Each member of a dispatchable type in the API index, and what `se_get` and `se_call` \
         do with it. Made by `solidedge-mcp coverage`; counts only."
            .to_owned(),
        String::new(),
    ];
    for section in [totals(tally), modes(tally), parameters(&tally.totals), libraries(tally)] {
        lines.extend(section);
        lines.push(String::new());
    }
    lines.push(not_counted(tally));
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
