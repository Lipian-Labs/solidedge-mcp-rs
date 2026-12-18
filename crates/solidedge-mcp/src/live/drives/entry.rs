// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drives` with `name`: the entry, whether it is in a loop, the check of a proposed
//! `formula`, and the trees of what drives it and what follows it.

use std::fmt::Write as _;

use super::view::{LOOP_ERROR, PARTIAL, View};
use super::{DrivesRequest, finish};
use crate::backend::drives::loops::{components, loop_through, loop_with, shortest_loop};
use crate::backend::drives::tree::{Direction, tree};
use crate::backend::drives::{DrivesRead, TableState};
use crate::live::{MAX_NAME_CHARS, safe_text};

/// The entry `request.name` names in the asked document, as a node; or the text of an
/// error result.
fn find(view: &View<'_>, name: &str) -> Result<(usize, usize), String> {
    let read = view.read;
    let Some(focus) = read.focus() else {
        return Err("No document is active in Solid Edge. Give `document` (se_documents lists \
                    the open documents), or open one in Solid Edge."
            .to_owned());
    };
    let label = view.doc(focus);
    let doc = read.documents.get(focus).ok_or_else(|| "Nothing was read.".to_owned())?;
    if doc.state != TableState::Read {
        let why = View::doc_state(doc).unwrap_or_default();
        return Err(format!("The variables of \"{label}\" cannot be shown: {why}."));
    }
    let node = view.graph.find(focus, name).and_then(|e| view.graph.entry_node(focus, e));
    let Some(node) = node else {
        let partial = if doc.is_complete() { "" } else { ", not the whole table" };
        return Err(format!(
            "No variable or dimension named \"{}\" in \"{label}\" ({} entries read{partial}). \
             Names and system names are compared whole, ignoring case; se_variables lists \
             them.",
            safe_text(name, MAX_NAME_CHARS),
            doc.entries.len()
        ));
    };
    Ok((focus, node))
}

/// Whether the entry is in a loop now.
fn loop_line(view: &View<'_>, node: usize) -> String {
    let found = components(&view.graph);
    let Some(component) = found.iter().find(|c| c.binary_search(&node).is_ok()) else {
        return "Loops: it is in none.\n".to_owned();
    };
    // The loop shown runs through the entry itself, not just through its component.
    let path = loop_through(&view.graph, component, node)
        .unwrap_or_else(|| shortest_loop(&view.graph, component));
    let files = view.files_of(&path);
    let place =
        if files > 1 { format!("across {files} files") } else { "inside one document".to_owned() };
    format!("LOOP: it is in a loop {place}: {}. {LOOP_ERROR}\n", view.loop_text(&path))
}

/// The check of `formula` for the entry `node` of document `doc`.
fn check_lines(view: &mut View<'_>, (doc, node): (usize, usize), formula: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let read = view.read;
    let uses = view.graph.targets(read, doc, formula);
    let shown = format!("Giving {} the formula \"{}\"", view.node(node), view.formula(formula));
    match loop_with(&view.graph, node, &uses) {
        Some(path) if view.files_of(&path) > 1 => rows.push(format!(
            "CHECK: {shown} would close a loop across {} files: {}. Solid Edge would accept it \
             without a word, and every update would then change the sizes again (with a factor \
             below 1 they shrink towards zero). Do not send it.\n",
            view.files_of(&path),
            view.loop_text(&path)
        )),
        Some(path) => rows.push(format!(
            "CHECK: {shown} would close a loop inside one document: {}. Solid Edge refuses such \
             a formula (0x80010007).\n",
            view.loop_text(&path)
        )),
        None if read.is_complete() => {
            rows.push(format!("Check: {shown} closes no loop.\n"));
        }
        None => {
            rows.push(format!("Check: {shown} closes no loop among the entries read. {PARTIAL}\n"))
        }
    }
    let unknown = view.graph.unknown_names(doc, formula);
    if !unknown.is_empty() {
        let names: Vec<String> = unknown.iter().map(|n| safe_text(n, MAX_NAME_CHARS)).collect();
        rows.push(format!(
            "Names its table does not have: {} (fine for units and functions; Solid Edge \
             refuses other unknown names).\n",
            names.join(", ")
        ));
    }
    rows
}

/// The lines each tree's title and cut note can take.
const TREE_EXTRA_LINES: usize = 2;

/// How many rows the tree up and the tree down may each show, so that both fit in the
/// `room` lines left: each gets what it needs, and when that is too much, half each, with
/// what one leaves unused going to the other.
fn shares(view: &View<'_>, node: usize, (depth, room): (usize, usize)) -> (usize, usize) {
    let rows = room.saturating_sub(TREE_EXTRA_LINES.saturating_mul(2)).max(2);
    let size = |d: Direction| tree(&view.graph, node, d, (depth, rows)).rows.len();
    let (up, down) = (size(Direction::Up), size(Direction::Down));
    let half = rows.div_euclid(2);
    let up_share = up.min(rows.saturating_sub(down.min(half)));
    (up_share.max(1), rows.saturating_sub(up_share).max(1))
}

/// A tree as rows under a title, at most `keep` of them.
fn tree_lines(
    view: &View<'_>,
    (node, direction): (usize, Direction),
    (depth, keep): (usize, usize),
) -> Vec<String> {
    let title = match direction {
        Direction::Up => "What drives it (what its formula uses)",
        Direction::Down => "What follows it (whose formulas use it)",
    };
    let mut rows = vec![format!("{title}, {depth} level(s):\n")];
    let grown = tree(&view.graph, node, direction, (depth, keep));
    for row in &grown.rows {
        let indent = "  ".repeat(row.depth);
        let mut line = if row.repeat {
            format!("{indent}- {} (shown above)", view.node(row.node))
        } else {
            format!("{indent}- {}", view.row(row.node))
        };
        if row.hidden > 0 {
            let _ = write!(line, " (+{} below the depth limit)", row.hidden);
        }
        line.push('\n');
        rows.push(line);
    }
    if grown.cut {
        rows.push("(this tree was cut at `limit` lines)\n".to_owned());
    }
    rows
}

/// `se_drives` with `name`.
pub(super) fn text(
    read: &DrivesRead,
    request: &DrivesRequest,
    max_chars: usize,
) -> Result<String, String> {
    let name = request.name.as_deref().unwrap_or_default();
    let mut view = View::new(read, request.paths);
    let (doc, node) = find(&view, name)?;
    let mut rows = vec![loop_line(&view, node)];
    if let Some(formula) = request.formula.as_deref() {
        rows.extend(check_lines(&mut view, (doc, node), formula));
    }
    let room = request.limit.saturating_sub(rows.len());
    let (up, down) = shares(&view, node, (request.depth, room));
    rows.extend(tree_lines(&view, (node, Direction::Up), (request.depth, up)));
    rows.extend(tree_lines(&view, (node, Direction::Down), (request.depth, down)));
    let header = format!("{}\n", view.row(node));
    Ok(finish(&header, rows, (read, request.limit, max_chars)))
}
