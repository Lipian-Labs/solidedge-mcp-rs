// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_occurrences` and `se_bom`: their arguments, the choice of the document (by name or full
//! path through [`select`](super::select), else the active one), and the text of an
//! [`OccurrenceTree`]. The bill of materials' text is in [`super::bom`].

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::{MAX_NAME_CHARS, MAX_PATH_CHARS, quoted_name, safe_text};
use crate::backend::{
    AssemblyRead, Backend, BackendError, DialogInfo, DocumentKind, DocumentRef, ListOptions,
    OccurrenceInfo, OccurrenceOptions, OccurrenceTree, ReadStats, file_name,
};

/// `se_occurrences` occurrences read per call: default and maximum.
pub const OCCURRENCE_LIMIT: (usize, usize) = (200, 1000);
/// The deepest `depth` `se_occurrences` takes (and the most levels of a `from` path).
pub const MAX_DEPTH: usize = 8;
/// How many documents are searched for `document` (as `se_document` does).
pub const DOCUMENT_SEARCH: usize = 1000;
/// The longest `document` the tools take, in bytes.
pub const MAX_DOCUMENT_BYTES: usize = 2048;
/// The longest `from` path, in bytes.
pub const MAX_FROM_BYTES: usize = 128;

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

/// One request of `se_occurrences`, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRequest {
    /// The document asked for; `None`: the active one.
    pub document: Option<String>,
    /// What to read (its `document` is replaced once the document is chosen).
    pub options: OccurrenceOptions,
    /// Whether to show full paths.
    pub paths: bool,
}

/// The text of an error result for an over-long string argument.
fn too_long(what: &str, text: &str, limit: usize) -> Option<String> {
    (text.len() > limit).then(|| {
        format!("`{what}` is {} bytes long, over the {limit}-byte limit; shorten it.", text.len())
    })
}

/// A blank optional argument counts as absent.
fn given(text: Option<&String>) -> Option<&str> {
    text.map(|t| t.trim()).filter(|t| !t.is_empty())
}

/// `document` checked: absent, or a name of at most [`MAX_DOCUMENT_BYTES`].
///
/// # Errors
///
/// The text of an error result.
pub fn document_arg(document: Option<&String>) -> Result<Option<String>, String> {
    if let Some(e) = document.and_then(|d| too_long("document", d, MAX_DOCUMENT_BYTES)) {
        return Err(e);
    }
    Ok(given(document).map(str::to_owned))
}

impl TreeRequest {
    /// The request `args` make, with defaults and limits applied.
    ///
    /// # Errors
    ///
    /// The text of an error result for an over-long or malformed argument.
    pub fn new(args: &OccurrencesArgs) -> Result<Self, String> {
        let document = document_arg(args.document.as_ref())?;
        if let Some(e) = args.from.as_ref().and_then(|f| too_long("from", f, MAX_FROM_BYTES)) {
            return Err(e);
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
        let from = match given(args.from.as_ref()) {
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
            document,
            options: OccurrenceOptions {
                document: DocumentRef::Active,
                depth,
                from,
                max_occurrences: limit,
            },
            paths: args.paths.unwrap_or(false),
        })
    }
}

/// The document `name` names among the open documents (by [`select`](super::select), so a
/// bare name must be unique in a complete search), or the active one when `name` is `None`.
/// The inner `Err` is the text of an error result.
///
/// # Errors
///
/// When the documents cannot be listed.
pub fn choose(
    backend: &dyn Backend,
    name: Option<&str>,
) -> Result<Result<DocumentRef, String>, BackendError> {
    let Some(name) = name else {
        return Ok(Ok(DocumentRef::Active));
    };
    let list =
        backend.documents(ListOptions { offset: 0, limit: DOCUMENT_SEARCH, with_paths: true })?;
    let doc = match super::select(&list, name) {
        Ok(doc) => doc,
        Err(text) => return Ok(Err(text)),
    };
    let Some(at) = list.items.iter().position(|d| std::ptr::eq(d, doc)) else {
        return Ok(Err(format!(
            "\"{}\" could not be found again.",
            safe_text(name, MAX_NAME_CHARS)
        )));
    };
    Ok(Ok(DocumentRef::At {
        index: list.offset.saturating_add(at),
        name: doc.name.clone(),
        full_path: doc.full_path.clone(),
    }))
}

/// Run `se_occurrences` on `backend`: choose the document, then read the tree.
///
/// # Errors
///
/// Any [`BackendError`] of the two calls.
pub fn fetch_tree(
    backend: &dyn Backend,
    request: &TreeRequest,
) -> Result<Result<AssemblyRead<OccurrenceTree>, String>, BackendError> {
    let document = match choose(backend, request.document.as_deref())? {
        Ok(document) => document,
        Err(text) => return Ok(Err(text)),
    };
    let options = OccurrenceOptions { document, ..request.options.clone() };
    backend.occurrences(&options).map(Ok)
}

/// The kinds `tool` works on, as a sentence.
fn assembly_kinds() -> &'static str {
    "assembly, weldment assembly and synchronous assembly documents"
}

/// The error text for a document that is not an assembly: "\"Widget.par\" is a part; ...".
#[must_use]
pub fn wrong_type(tool: &str, name: Option<&str>, kind: DocumentKind) -> String {
    let article = match kind.label().chars().next() {
        Some('a' | 'e' | 'i' | 'o' | 'u') => "an",
        _ => "a",
    };
    format!(
        "{} is {article} {}; {tool} needs an assembly. It reads {}; se_documents lists the open \
         documents with their types.",
        quoted_name(name),
        kind.label(),
        assembly_kinds()
    )
}

/// The error text when no document is active.
#[must_use]
pub fn no_active(tool: &str) -> String {
    format!(
        "No document is active in Solid Edge, so {tool} has no assembly to read. Give `document` \
         (se_documents lists the open documents), or make an assembly active in Solid Edge."
    )
}

/// The answer of `tool` for a backend result: `Ok` text of a normal result, `Err` text of an
/// error result (with the dialog advice for a busy or silent Solid Edge).
///
/// # Errors
///
/// The text of an error result.
pub fn answer<T>(
    tool: &str,
    result: Result<Result<AssemblyRead<T>, String>, BackendError>,
    dialog: Option<&DialogInfo>,
    render: impl FnOnce(&T) -> String,
) -> Result<String, String> {
    match result {
        Ok(Ok(AssemblyRead::Read(data))) => Ok(render(&data)),
        Ok(Ok(AssemblyRead::NoActiveDocument)) => Err(no_active(tool)),
        Ok(Ok(AssemblyRead::NotAnAssembly { name, kind })) => {
            Err(wrong_type(tool, name.as_deref(), kind))
        }
        Ok(Err(text)) => Err(text),
        Err(err) => Err(super::error_text(&err, dialog)),
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// `"Frame.asm" (assembly)`.
pub(super) fn document_title(name: Option<&str>, kind: Option<DocumentKind>) -> String {
    format!(
        "{} ({})",
        quoted_name(name),
        kind.map_or_else(|| "type unknown".to_owned(), DocumentKind::label)
    )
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

/// `se_occurrences`: the rows of `tree` read with `depth` levels and a cap of `limit`
/// occurrences, as many as fit in `max_chars` with the header and the footer (which always
/// fit). The footer says where to go on and what the read cost.
#[must_use]
pub fn tree(
    tree: &OccurrenceTree,
    depth: usize,
    from: &[usize],
    limit: usize,
    paths: bool,
    max_chars: usize,
) -> String {
    let mut header = format!(
        "Occurrences of {}, {}: {} at the top level.\n",
        document_title(tree.document.as_deref(), tree.kind),
        if depth <= 1 { "top level only".to_owned() } else { format!("{depth} levels") },
        tree.top_level
    );
    if !from.is_empty() {
        let _ = writeln!(header, "From occurrence {}:", path_text(from));
    }
    if tree.top_level == 0 {
        header.push_str("The assembly has no occurrences.\n");
    }
    let footer = |shown: usize| {
        let mut text = String::new();
        match tree.items.get(shown) {
            Some(first_left) => {
                let _ = writeln!(
                    text,
                    "More: this answer reached its size limit; call again with from=\"{}\" to go \
                     on.",
                    path_text(&first_left.path)
                );
            }
            None => {
                if let Some(next) = &tree.next {
                    let _ = writeln!(
                        text,
                        "More: the read stopped after {limit} occurrence{} (`limit`, at most {}); \
                         call again with from=\"{}\" to go on.",
                        plural(limit),
                        OCCURRENCE_LIMIT.1,
                        path_text(next)
                    );
                }
            }
        }
        text.push_str(&stats_line(&tree.stats));
        text
    };
    let rows: Vec<String> =
        tree.items.iter().map(|i| format!("{}\n", occurrence_line(i, paths))).collect();
    let shown = fit(&|_| header.clone(), &rows, max_chars, &footer);
    let mut out = header;
    for row in rows.iter().take(shown) {
        out.push_str(row);
    }
    out.push_str(&footer(shown));
    out
}

/// How many of `rows` fit in `max_chars` with `header(shown)` and `footer(shown)`: at least
/// one when there is one.
pub(super) fn fit(
    header: &dyn Fn(usize) -> String,
    rows: &[String],
    max_chars: usize,
    footer: &dyn Fn(usize) -> String,
) -> usize {
    let chars = |s: &str| s.chars().count();
    let mut shown = usize::from(!rows.is_empty());
    let mut body = rows.first().map_or(0, |r| chars(r));
    for row in rows.iter().skip(1) {
        let more = shown.saturating_add(1);
        let body_more = body.saturating_add(chars(row));
        let size =
            chars(&header(more)).saturating_add(body_more).saturating_add(chars(&footer(more)));
        if size > max_chars {
            break;
        }
        shown = more;
        body = body_more;
    }
    shown
}

#[cfg(test)]
mod tests;
