// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_occurrences`: its arguments and the text of an [`OccurrenceTree`], and what `se_bom`
//! shares with it (how a file and the read's cost are shown). The document is chosen by
//! [`resolve`](super::properties::resolve), as for every tool that reads one document; the bill
//! of materials' text is in [`super::bom`].

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::properties::{document_label, fit, not_read, plural, resolve};
use super::{MAX_NAME_CHARS, MAX_PATH_CHARS, quoted_name, safe_text};
use crate::backend::{
    Backend, BackendError, DocumentRead, OccurrenceInfo, OccurrenceOptions, OccurrenceTree,
    ReadStats, file_name,
};

/// `se_occurrences` occurrences read per call: default and maximum.
pub const OCCURRENCE_LIMIT: (usize, usize) = (200, 1000);
/// The deepest `depth` `se_occurrences` takes (and the most levels of a `from` path).
pub const MAX_DEPTH: usize = 8;
/// The longest `from` path, in bytes.
pub const MAX_FROM_BYTES: usize = 128;
/// What `se_occurrences` and `se_bom` read, for their wrong-kind error.
pub const WORKS_ON: &str =
    "assembly documents (assembly, weldment assembly and synchronous assembly)";

/// Input of `se_occurrences`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct OccurrencesArgs {
    /// The assembly: its name as se_documents lists it (whole, ignoring case) or its full
    /// path; leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// How many levels to show: 1 (the default) is the top level only, at most 8.
    #[schemars(range(min = 1, max = 8))]
    pub depth: Option<u32>,
    /// The most occurrences to read (default 200, at most 1000); the answer says where to go
    /// on.
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    /// The first top-level occurrence to read, 0-based (default 0).
    pub offset: Option<u32>,
    /// Go on from this occurrence, as the rows and the answer's last lines name it: its
    /// 1-based positions from the top level, such as "2/5" (the fifth sub-occurrence of the
    /// second top-level occurrence). Overrides `offset`.
    #[schemars(length(max = 128))]
    pub from: Option<String>,
    /// Show the full path of each referenced file instead of its file name (default false).
    pub paths: Option<bool>,
}

/// An occurrence path as the tools show it: "2/5/1".
#[must_use]
pub fn path_text(path: &[usize]) -> String {
    let parts: Vec<String> = path.iter().map(usize::to_string).collect();
    parts.join("/")
}

/// An occurrence path as the tools take it ("2/5/1": 1-based, at most [`MAX_DEPTH`] levels).
///
/// # Errors
///
/// The text of an error result when `text` is not such a path.
pub fn parse_path(text: &str) -> Result<Vec<usize>, String> {
    let bad = || {
        format!(
            "`from` must be an occurrence path such as \"2/5\": 1-based positions from the top \
             level, separated by \"/\", at most {MAX_DEPTH} levels, as the rows show them."
        )
    };
    let mut path = Vec::new();
    for part in text.trim().split('/') {
        let part = part.trim();
        if part.is_empty() || part.len() > 9 || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        match part.parse::<usize>() {
            Ok(n) if n >= 1 => path.push(n),
            _ => return Err(bad()),
        }
    }
    if path.len() > MAX_DEPTH {
        return Err(bad());
    }
    Ok(path)
}

/// One request of `se_occurrences`, checked (the document is chosen apart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRequest {
    /// What to read.
    pub options: OccurrenceOptions,
    /// Whether to show full paths.
    pub paths: bool,
}

impl TreeRequest {
    /// The request `args` make, with defaults and limits applied; `document` is not looked at.
    ///
    /// # Errors
    ///
    /// The text of an error result for an over-long or malformed `from`.
    pub fn new(args: &OccurrencesArgs) -> Result<Self, String> {
        if let Some(from) = args.from.as_ref().filter(|f| f.len() > MAX_FROM_BYTES) {
            return Err(format!(
                "`from` is {} bytes long, over the {MAX_FROM_BYTES}-byte limit; shorten it.",
                from.len()
            ));
        }
        let depth =
            args.depth.map_or(1, |d| usize::try_from(d).unwrap_or(MAX_DEPTH)).clamp(1, MAX_DEPTH);
        let (offset, limit) = crate::render::clamp_page(
            args.offset,
            args.limit,
            OCCURRENCE_LIMIT.0,
            OCCURRENCE_LIMIT.1,
            usize::MAX,
        );
        let from = match args.from.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(text) => {
                let path = parse_path(text)?;
                if path.len() > depth {
                    return Err(format!(
                        "`from` \"{}\" is {} levels deep, below `depth` {depth}; give a `depth` of \
                         at least {}.",
                        path_text(&path),
                        path.len(),
                        path.len()
                    ));
                }
                path
            }
            None if offset > 0 => vec![offset.saturating_add(1)],
            None => Vec::new(),
        };
        Ok(Self {
            options: OccurrenceOptions { depth, from, max_occurrences: limit },
            paths: args.paths.unwrap_or(false),
        })
    }
}

/// The referenced file as shown: its name, or its full path when `paths`.
pub(super) fn shown_file(file: &str, paths: bool) -> String {
    if paths {
        format!("\"{}\"", safe_text(file, MAX_PATH_CHARS))
    } else {
        format!("\"{}\"", safe_text(file_name(file), MAX_NAME_CHARS))
    }
}

/// "Read 12 occurrences in 3.4 ms (61 calls to Solid Edge)."
#[must_use]
pub fn stats_line(stats: &ReadStats) -> String {
    format!(
        "Read {} occurrence{} in {:.1} ms ({} call{} to Solid Edge).\n",
        stats.occurrences,
        plural(stats.occurrences),
        stats.elapsed.as_secs_f64() * 1000.0,
        stats.calls,
        plural(stats.calls)
    )
}

/// One row of the tree, indented by its level.
fn occurrence_line(info: &OccurrenceInfo, paths: bool) -> String {
    let level = info.path.len();
    let indent = "  ".repeat(level.saturating_sub(1));
    let mut line = format!("{indent}- {}", path_text(&info.path));
    if !info.read {
        line.push_str(" (Solid Edge did not return this occurrence)");
        return line;
    }
    let _ = write!(line, " {}", quoted_name(info.name.as_deref()));
    match info.file.as_deref() {
        Some(file) => {
            let _ = write!(line, ", file {}", shown_file(file, paths));
        }
        None => line.push_str(", file unknown"),
    }
    let mut flag = |text: &str| {
        line.push_str(", ");
        line.push_str(text);
    };
    match info.assembly {
        Some(true) => match info.children {
            Some(n) => flag(&format!("assembly of {n} sub-occurrence{}", plural(n))),
            None => flag("assembly (its sub-occurrences could not be counted)"),
        },
        Some(false) => {}
        None => flag("assembly unknown"),
    }
    if level == 1 {
        match info.quantity {
            Some(1) => {}
            Some(n) => flag(&format!("quantity {n}")),
            None => flag("quantity unknown"),
        }
    }
    match info.visible {
        Some(false) => flag("hidden"),
        Some(true) => {}
        None => flag("visibility unknown"),
    }
    if level == 1 {
        match info.reference_only {
            Some(true) => flag("reference only"),
            Some(false) => {}
            None => flag("reference-only unknown"),
        }
    }
    match info.in_reports {
        Some(false) => flag("not in reports"),
        Some(true) => {}
        None => flag("reports unknown"),
    }
    line
}

/// `from="3/1"`, with the depth to keep when it is not 1.
fn go_on(path: &[usize], depth: usize) -> String {
    if depth > 1 {
        format!("from=\"{}\" and depth={depth}", path_text(path))
    } else {
        format!("from=\"{}\"", path_text(path))
    }
}

/// `se_occurrences`: the rows of `read` (read as `request` asked), as many as fit in
/// `max_chars` with the header and the footer, which always fit. The footer says where to go
/// on (after the last row shown), how many rows shown Solid Edge did not return, and what the
/// read cost.
///
/// # Errors
///
/// The text of an error result when nothing was read (no active document, wrong kind).
pub fn tree(
    read: &DocumentRead<OccurrenceTree>,
    request: &TreeRequest,
    max_chars: usize,
) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_occurrences", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data: tree } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let OccurrenceOptions { depth, ref from, max_occurrences: limit } = request.options;
    let mut header = format!(
        "Occurrences of {}, {}: {} at the top level.\n",
        document_label(document),
        if depth <= 1 { "top level only".to_owned() } else { format!("{depth} levels") },
        tree.top_level
    );
    if !from.is_empty() {
        let _ = writeln!(header, "From occurrence {}:", path_text(from));
    }
    if tree.top_level == 0 {
        header.push_str("The assembly has no occurrences.\n");
    }
    let footer = |shown: usize, _cut: bool| {
        let mut text = String::new();
        match tree.items.get(shown) {
            Some(first_left) => {
                let _ = writeln!(
                    text,
                    "More: this answer reached its size limit; call again with {} to go on.",
                    go_on(&first_left.path, depth)
                );
            }
            None => {
                if let Some(next) = &tree.next {
                    let _ = writeln!(
                        text,
                        "More: the read stopped after {limit} occurrence{} (`limit`, at most {}); \
                         call again with {} to go on.",
                        plural(limit),
                        OCCURRENCE_LIMIT.1,
                        go_on(next, depth)
                    );
                }
            }
        }
        let unread = tree.items.iter().take(shown).filter(|i| !i.read).count();
        if unread > 0 {
            let _ = writeln!(
                text,
                "{unread} occurrence{} shown could not be read; each keeps its place.",
                plural(unread)
            );
        }
        text.push_str(&stats_line(&tree.stats));
        text
    };
    let rows: Vec<String> =
        tree.items.iter().map(|i| format!("{}\n", occurrence_line(i, request.paths))).collect();
    Ok(fit(&|_| header.clone(), &rows, &footer, max_chars))
}

/// The occurrence tree of the assembly `document` names (or the active one), rendered within
/// `max_chars`. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    request: &TreeRequest,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    let read = backend.occurrences(&target, &request.options)?;
    Ok(tree(&read, request, max_chars))
}

#[cfg(test)]
mod tests;
