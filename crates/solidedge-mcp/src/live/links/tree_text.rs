// SPDX-License-Identifier: MIT OR Apache-2.0
//! The text of `se_links`: one row per link, indented by level, then the totals, the warnings
//! and what the walk cost.

use std::fmt::Write as _;

use crate::backend::links::paths::{dir_of, relative};
use crate::backend::links::{
    FILE_LIMIT, LinkInfo, LinkTree, LinksRequest, STATUS_NOT_FOUND, STATUS_OK, WalkStop,
};
use crate::live::properties::{fit, plural};
use crate::live::{MAX_PATH_CHARS, safe_text};

/// A path as shown: relative to `base` when inside it, else in full; in double quotes.
fn shown(base: &str, path: &str) -> String {
    let text = relative(base, path).unwrap_or(path);
    format!("\"{}\"", safe_text(text, MAX_PATH_CHARS))
}

/// The link's status in words.
fn status_words(status: Option<i64>) -> String {
    match status {
        Some(STATUS_OK) => "found".to_owned(),
        Some(STATUS_NOT_FOUND) => "NOT FOUND at the link (status 6)".to_owned(),
        Some(n) => format!("status {n}"),
        None => "status unknown".to_owned(),
    }
}

/// One row of the tree.
fn link_line(info: &LinkInfo, base: &str, depth: usize) -> String {
    let level = info.path.len();
    let indent = "  ".repeat(level.saturating_sub(1));
    let place: Vec<String> = info.path.iter().map(usize::to_string).collect();
    let mut line = format!("{indent}- {}", place.join("/"));
    let Some(full) = info.full_name.as_deref() else {
        line.push_str(" (Design Manager did not return this link)");
        return line;
    };
    let _ = write!(line, " {}: {}", shown(base, full), status_words(info.status));
    if info.on_disk == Some(false) && info.status != Some(STATUS_NOT_FOUND) {
        line.push_str(", not on disk");
    }
    if info.other_server {
        line.push_str(", on another server or of an unusual form (not looked up, its own links not read)");
    }
    if let Some(instead) = info.opens_instead.as_deref() {
        let instead = shown(base, instead);
        let _ = write!(line, ", Solid Edge opens {instead} next to its parent instead");
    }
    if info.outside {
        line.push_str(", OUTSIDE the folder");
    }
    if info.shown_above {
        line.push_str(" (shown above)");
    } else if let Some(n) = info.links.filter(|n| *n > 0 && level >= depth) {
        let _ = write!(line, "; {n} link{} below (raise `depth` to see them)", plural(n));
    }
    line
}

/// The counts of the footer.
#[derive(Default)]
struct Totals {
    links: usize,
    missing: usize,
    outside: usize,
    above: usize,
    instead: usize,
    unread: usize,
}

fn totals(items: &[LinkInfo]) -> Totals {
    let mut t = Totals { links: items.len(), ..Totals::default() };
    for info in items {
        let add = |n: &mut usize, yes: bool| {
            if yes {
                *n = n.saturating_add(1);
            }
        };
        let missing = info.status == Some(STATUS_NOT_FOUND) || info.on_disk == Some(false);
        add(&mut t.missing, missing);
        add(&mut t.outside, info.outside);
        add(&mut t.above, info.shown_above);
        add(&mut t.instead, info.opens_instead.is_some());
        add(&mut t.unread, info.full_name.is_none());
    }
    t
}

/// The header: which file, how deep, which folder paths are shown relative to.
fn header(tree: &LinkTree, request: &LinksRequest, base: &str) -> String {
    let levels = match request.depth {
        1 => "its own links only".to_owned(),
        n => format!("{n} levels"),
    };
    let mut out = format!("Links of \"{}\", {levels}.\n", safe_text(&tree.root, MAX_PATH_CHARS));
    let base = safe_text(base, MAX_PATH_CHARS);
    let _ = writeln!(out, "Paths inside \"{base}\" are shown relative to it.");
    match tree.root_links {
        Some(0) => out.push_str("The file has no links.\n"),
        Some(n) => {
            let _ = writeln!(out, "It has {n} link{} of its own.", plural(n));
        }
        None => {}
    }
    out
}

/// The footer: where the walk stopped, the totals, the warnings, the notes and the cost.
fn footer(tree: &LinkTree, request: &LinksRequest, shown: usize) -> String {
    let mut out = String::new();
    if shown < tree.items.len() {
        let _ = writeln!(
            out,
            "This answer reached its size limit after {shown} of {} links; give a smaller \
             `depth`, or the file of a sub-assembly.",
            tree.items.len()
        );
    }
    out.push_str(&stop_line(tree.stop));
    let t = totals(&tree.items);
    out.push_str(&totals_line(&t, tree.stats.files.saturating_sub(1), request));
    warnings(&mut out, &t, request);
    for note in &tree.notes {
        let _ = writeln!(out, "Note: {}", safe_text(note, MAX_PATH_CHARS));
    }
    let _ = writeln!(
        out,
        "Read {} file{} in {:.1} ms ({} call{} to Design Manager); nothing was changed.",
        tree.stats.files,
        plural(tree.stats.files),
        tree.stats.elapsed.as_secs_f64() * 1000.0,
        tree.stats.calls,
        plural(tree.stats.calls)
    );
    out
}

/// Where the walk stopped early, if it did.
fn stop_line(stop: Option<WalkStop>) -> String {
    match stop {
        Some(WalkStop::Files(n)) => format!(
            "The walk stopped after {n} files (`limit`, at most {}); deeper links are not shown.\n",
            FILE_LIMIT.1
        ),
        Some(WalkStop::Time(spent)) => format!(
            "The walk stopped after {} s (its time limit); deeper links are not shown.\n",
            spent.as_secs()
        ),
        None => String::new(),
    }
}

/// "Totals: 5 links to 4 files; 1 missing; ...".
fn totals_line(t: &Totals, files: usize, request: &LinksRequest) -> String {
    let mut line =
        format!("Totals: {} link{} to {files} file{}", t.links, plural(t.links), plural(files));
    let _ = write!(line, "; {} missing", t.missing);
    if request.folder.is_some() {
        let _ = write!(line, "; {} outside the folder", t.outside);
    }
    let _ = write!(line, "; {} shown above", t.above);
    if t.instead > 0 {
        let _ = write!(line, "; {} open a file next to their parent instead", t.instead);
    }
    if t.unread > 0 {
        let _ = write!(line, "; {} not returned by Design Manager", t.unread);
    }
    line.push_str(".\n");
    line
}

/// What to watch for: links outside the folder (the copy trap) and missing links.
fn warnings(out: &mut String, t: &Totals, request: &LinksRequest) {
    if t.outside > 0 {
        out.push_str(
            "Warning: a link that leads outside the folder opens the file THERE. When this file \
             is a copy, those links open the ORIGINALS, and changes made through the copy reach \
             them. se_links_repoint (full mode) can point them at the copies.\n",
        );
    } else if request.folder.is_none() {
        out.push_str(
            "Give `folder` (for a copy, the copy's folder) to mark every link that leads \
             outside it.\n",
        );
    }
    if t.missing > 0 {
        out.push_str(
            "Missing links open nothing; se_links_repoint (full mode) can point them at files \
             that exist.\n",
        );
    }
}

/// `se_links`: the rows of `tree`, as many as fit in `max_chars` with the header and the
/// footer.
///
/// # Errors
///
/// The text of an error result when Design Manager could not read the file as a model.
pub fn tree_text(
    tree: &LinkTree,
    request: &LinksRequest,
    max_chars: usize,
) -> Result<String, String> {
    if tree.root_status == Some(STATUS_NOT_FOUND) && tree.items.is_empty() {
        return Err(format!(
            "Design Manager opened \"{}\" with status 6: it is not a Solid Edge model it can \
             read, or it is damaged. No links were read.",
            safe_text(&tree.root, MAX_PATH_CHARS)
        ));
    }
    let base = request.folder.clone().unwrap_or_else(|| dir_of(&tree.root).to_owned());
    let rows: Vec<String> =
        tree.items.iter().map(|i| format!("{}\n", link_line(i, &base, request.depth))).collect();
    let head = header(tree, request, &base);
    Ok(fit(&|_| head.clone(), &rows, &|shown, _| footer(tree, request, shown), max_chars))
}
