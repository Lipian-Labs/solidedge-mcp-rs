// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drives`: what drives what among the variables and dimensions of every open document.
//! Without `name`, an overview: loops first (a loop across files is an error Solid Edge does
//! not report), then each document's counts, the inputs, and the warnings. With `name`, what
//! drives that entry and what follows it, as trees; with `formula` too, whether
//! giving it that formula would close a loop.
//!
//! The graph is in [`crate::backend::drives`]; names are shown by its `view` module.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::properties::{fit, plural, resolve};
use crate::backend::drives::direction::{Evidence, against, not_updated};
use crate::backend::drives::graph::formula_counts;
use crate::backend::drives::loops::{components, shortest_loop};
use crate::backend::drives::{DrivesOptions, DrivesRead, Stop, TableState};
use crate::backend::{Backend, BackendError};

mod entry;
mod view;

use view::{LOOP_ERROR, PARTIAL, View};

/// Lines per answer: default and maximum.
pub const LINE_LIMIT: (usize, usize) = (200, 1000);
/// Tree levels: default and maximum.
pub const DEPTH: (usize, usize) = (3, 10);
/// The longest `name`, in bytes.
pub const MAX_NAME_BYTES: usize = 256;
/// The longest `formula`, in bytes (a link holds a full path).
pub const MAX_FORMULA_BYTES: usize = 2048;

/// Input of `se_drives`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DrivesArgs {
    /// The document `name` belongs to: its name as se_documents lists it (whole, ignoring
    /// case) or its full path; leave it out for the active document. Every open document is
    /// read either way.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// A variable or dimension of that document (its name or system name, ignoring case):
    /// show what drives it and what follows it. Leave it out for an overview of all open
    /// documents.
    #[schemars(length(max = 256))]
    pub name: Option<String>,
    /// With `name`: a formula to check before sending it. Says whether giving `name` this
    /// formula would close a loop, across files too, and prints the loop.
    #[schemars(length(max = 2048))]
    pub formula: Option<String>,
    /// How many levels the trees show (default 3, at most 10).
    #[schemars(range(min = 1, max = 10))]
    pub depth: Option<u32>,
    /// The most lines to show (default 200, at most 1000).
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    /// Show full paths instead of file names (default false).
    pub paths: Option<bool>,
}

/// One request of `se_drives`, checked (the document is chosen apart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrivesRequest {
    /// The entry to show.
    pub name: Option<String>,
    /// The formula to check for `name`.
    pub formula: Option<String>,
    /// Tree levels.
    pub depth: usize,
    /// The most lines.
    pub limit: usize,
    /// Whether to show full paths.
    pub paths: bool,
}

fn clamp(value: Option<u32>, (default, max): (usize, usize)) -> usize {
    value.map_or(default, |v| usize::try_from(v).unwrap_or(max)).clamp(1, max)
}

impl DrivesRequest {
    /// The request `args` make, with defaults and limits applied.
    ///
    /// # Errors
    ///
    /// The text of an error result: an over-long `name` or `formula`, a blank `formula`, or a
    /// `formula` without `name`.
    pub fn new(args: &DrivesArgs) -> Result<Self, String> {
        for (what, text, max) in [
            ("name", args.name.as_ref(), MAX_NAME_BYTES),
            ("formula", args.formula.as_ref(), MAX_FORMULA_BYTES),
        ] {
            if let Some(text) = text.filter(|t| t.len() > max) {
                return Err(format!(
                    "`{what}` is {} bytes long, over the {max}-byte limit; shorten it.",
                    text.len()
                ));
            }
        }
        let name = args.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
        let formula = args.formula.as_deref();
        if formula.is_some_and(|f| f.trim().is_empty()) {
            return Err(
                "`formula` is blank; give the formula to check, or leave it out.".to_owned()
            );
        }
        if formula.is_some() && name.is_none() {
            return Err(
                "`formula` needs `name`: the variable or dimension that would get it.".to_owned()
            );
        }
        Ok(Self {
            name: name.map(str::to_owned),
            formula: formula.map(|f| f.trim().to_owned()),
            depth: clamp(args.depth, DEPTH),
            limit: clamp(args.limit, LINE_LIMIT),
            paths: args.paths.unwrap_or(false),
        })
    }
}

/// "Read 3 documents and 40 entries in 12.3 ms (200 calls to Solid Edge)."
fn stats_line(read: &DrivesRead) -> String {
    let documents = read.documents.len();
    let s = read.stats;
    format!(
        "Read {documents} document{} and {} entr{} in {:.1} ms ({} call{} to Solid Edge).\n",
        plural(documents),
        s.entries,
        if s.entries == 1 { "y" } else { "ies" },
        s.elapsed.as_secs_f64() * 1000.0,
        s.calls,
        plural(s.calls)
    )
}

/// Why the read was partial, as sentences; empty when it was whole.
fn partial_note(read: &DrivesRead) -> String {
    if read.is_complete() {
        return String::new();
    }
    let mut out = String::new();
    let tried = read.documents.iter().filter(|d| d.index.is_some()).count();
    match read.stopped {
        Some(Stop::Cap) => {
            let _ = write!(
                out,
                "Only {tried} of the {} open documents were read (the document cap). ",
                read.open
            );
        }
        Some(Stop::Time) => {
            let _ = write!(
                out,
                "The read stopped at the time limit after {tried} of the {} open documents. ",
                read.open
            );
        }
        None => {}
    }
    out.push_str(PARTIAL);
    out.push('\n');
    out
}

/// The loops, first in every answer.
fn loop_lines(view: &View<'_>, rows: &mut Vec<String>) {
    let found = components(&view.graph);
    if found.is_empty() && view.read.is_complete() {
        rows.push("Loops: none found.\n".to_owned());
        return;
    }
    if found.is_empty() {
        rows.push(format!("Loops: none found among the entries read. {PARTIAL}\n"));
        return;
    }
    rows.push(format!("LOOPS: {} found. {LOOP_ERROR}\n", found.len()));
    rows.push("In each loop, every name uses the next one in its formula.\n".to_owned());
    for (at, component) in found.iter().enumerate() {
        let path = shortest_loop(&view.graph, component);
        let files = view.files_of(&path);
        let place = if files > 1 {
            format!("across {files} files")
        } else {
            "inside one document (Solid Edge refuses such a loop, so it should not occur)"
                .to_owned()
        };
        rows.push(format!(
            "- Loop {} {place}, {} entr{} take part: {}\n",
            at.saturating_add(1),
            component.len(),
            if component.len() == 1 { "y" } else { "ies" },
            view.loop_text(&path)
        ));
    }
}

/// One line per document.
fn document_lines(view: &View<'_>, rows: &mut Vec<String>) {
    rows.push("Documents:\n".to_owned());
    for (at, doc) in view.read.documents.iter().enumerate() {
        let kind = doc.kind.map_or_else(|| "type unknown".to_owned(), |k| k.label());
        let asked = if doc.focus { ", the asked document" } else { "" };
        let mut line = format!("- {} ({kind}){asked}: ", view.doc(at));
        if doc.state == TableState::Read {
            let (formulas, linked) = formula_counts(view.read, at);
            let n = doc.entries.len();
            let _ = write!(
                line,
                "{n} entr{}, {formulas} with a formula, {linked} linking to another file",
                if n == 1 { "y" } else { "ies" }
            );
            if let Some(note) = View::doc_state(doc) {
                let _ = write!(line, "; {note}");
            }
        } else {
            line.push_str(&View::doc_state(doc).unwrap_or_default());
        }
        line.push('\n');
        rows.push(line);
    }
}

/// The inputs: entries without a formula that others use, most used first.
fn input_lines(view: &View<'_>, rows: &mut Vec<String>) {
    let mut inputs: Vec<(usize, usize)> = view
        .graph
        .used_by
        .iter()
        .enumerate()
        .filter(|(node, users)| {
            let input = view.entry(*node).is_some_and(|e| e.formula.as_deref() == Some(""));
            input && !users.is_empty()
        })
        .map(|(node, users)| (node, users.len()))
        .collect();
    inputs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    if inputs.is_empty() {
        rows.push("Inputs: none (no entry without a formula is used by another).\n".to_owned());
        return;
    }
    rows.push("Inputs (no formula, used by others; most used first):\n".to_owned());
    for (node, users) in inputs {
        rows.push(format!("- {}, used by {users}\n", view.row(node)));
    }
}

/// Warnings: links against the usual direction, links not updated yet, and links to
/// sources outside what was read.
fn warning_lines(view: &View<'_>, rows: &mut Vec<String>) {
    let mut lines = Vec::new();
    for warn in against(view.read, &view.graph) {
        let how = match (warn.evidence, view.graph.doc_of(warn.from)) {
            (Evidence::Contains, Some(doc)) => format!("{} contains that file", view.doc(doc)),
            _ => "by document type only: an assembly following a part".to_owned(),
        };
        lines.push(format!(
            "- {} follows {}, against the usual direction ({how}).\n",
            view.node(warn.from),
            view.node(warn.to)
        ));
    }
    for node in 0..view.graph.nodes.len() {
        if not_updated(view.read, &view.graph, node) {
            lines.push(format!("- {} is a link not updated yet.\n", view.row(node)));
        }
    }
    for (node, users) in view.graph.used_by.iter().enumerate() {
        if view.graph.entry_of(node).is_none() && !users.is_empty() {
            let n = users.len();
            let entries = if n == 1 { "entry" } else { "entries" };
            lines.push(format!("- {} is used by {n} {entries}.\n", view.node(node)));
        }
    }
    if lines.is_empty() {
        rows.push("Warnings: none.\n".to_owned());
        return;
    }
    rows.push("Warnings (allowed, but check them):\n".to_owned());
    rows.extend(lines);
}

/// The overview of every document read.
fn overview(read: &DrivesRead, request: &DrivesRequest, max_chars: usize) -> String {
    if read.open == 0 && read.documents.is_empty() {
        return "No documents are open in Solid Edge.\n".to_owned();
    }
    let view = View::new(read, request.paths);
    let mut rows = Vec::new();
    loop_lines(&view, &mut rows);
    document_lines(&view, &mut rows);
    input_lines(&view, &mut rows);
    warning_lines(&view, &mut rows);
    let header = format!(
        "What drives what among the variables and dimensions of {} open document{}.\n",
        read.open,
        plural(read.open)
    );
    finish(&header, rows, (read, request.limit, max_chars))
}

/// What [`finish`] fits the answer to: the read, the most lines, the most characters.
type Fit<'r> = (&'r DrivesRead, usize, usize);

/// `header`, the rows (at most `limit`, as many as fit in `max_chars`), and a footer with
/// the partial-read note and the cost.
fn finish(header: &str, rows: Vec<String>, (read, limit, max_chars): Fit<'_>) -> String {
    let total = rows.len();
    let rows: Vec<String> = rows.into_iter().take(limit).collect();
    let footer = |shown: usize, _cut: bool| {
        let mut text = String::new();
        if shown < total {
            let _ = writeln!(
                text,
                "More: {} more line{} not shown; call again with a larger `limit` (at most {}) or \
                 with `name` for one entry.",
                total.saturating_sub(shown),
                plural(total.saturating_sub(shown)),
                LINE_LIMIT.1
            );
        }
        text.push_str(&partial_note(read));
        text.push_str("Values are Solid Edge's internal values (metres, radians).\n");
        text.push_str(&stats_line(read));
        text
    };
    fit(&|_| header.to_owned(), &rows, &footer, max_chars)
}

/// The answer to `request` from `read`.
///
/// # Errors
///
/// The text of an error result when `name` cannot be shown.
pub fn text(
    read: &DrivesRead,
    request: &DrivesRequest,
    max_chars: usize,
) -> Result<String, String> {
    if request.name.is_some() {
        return entry::text(read, request, max_chars);
    }
    Ok(overview(read, request, max_chars))
}

/// What drives what in the open documents (`document`, or the active one, first), rendered
/// within `max_chars`. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    request: &DrivesRequest,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    let read = backend.drives(&target, &DrivesOptions::default())?;
    Ok(text(&read, request, max_chars))
}

#[cfg(test)]
mod tests;
