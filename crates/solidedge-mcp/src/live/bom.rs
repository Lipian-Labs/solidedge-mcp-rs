// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_bom`: its arguments and the text of a [`Bom`].

use std::collections::HashMap;
use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::occurrences::{choose, document_arg, document_title, fit, shown_file, stats_line};
use crate::backend::{
    AssemblyRead, Backend, BackendError, Bom, BomLevels, BomOptions, BomRow, DocumentRef,
    MAX_BOM_LEVELS, file_name,
};

/// `se_bom` rows per call: default and maximum.
pub const BOM_ROW_LIMIT: (usize, usize) = (200, 1000);
/// `se_bom` occurrences read per call: default and maximum.
pub const BOM_READ_LIMIT: (usize, usize) = (2000, 10_000);

/// How deep `se_bom` goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LevelsArg {
    /// The top-level occurrences only.
    Top,
    /// Down to the parts; sub-assemblies are rows of their own too.
    All,
}

/// Input of `se_bom`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct BomArgs {
    /// The assembly: its name as se_documents lists it (whole, ignoring case) or its full
    /// path; leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// "all" (the default): every level, quantities multiplied down, sub-assemblies listed as
    /// rows too; "top": the top-level occurrences only.
    pub levels: Option<LevelsArg>,
    /// The most rows (distinct files) to show (default 200, at most 1000).
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    /// The first row to show, 0-based (default 0); the answer says which offset gets the next
    /// ones.
    pub offset: Option<u32>,
    /// The most occurrences to read from Solid Edge (default 2000, at most 10000); when the
    /// assembly has more, the totals are partial and the answer says so.
    #[schemars(range(min = 1, max = 10000))]
    pub max_occurrences: Option<u32>,
    /// Show the full path of each file instead of its file name (default false).
    pub paths: Option<bool>,
}

/// One request of `se_bom`, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BomRequest {
    /// The document asked for; `None`: the active one.
    pub document: Option<String>,
    /// What to read (its `document` is replaced once the document is chosen).
    pub options: BomOptions,
    /// The first row to show.
    pub offset: usize,
    /// The most rows to show.
    pub limit: usize,
    /// Whether to show full paths.
    pub paths: bool,
}

impl BomRequest {
    /// The request `args` make, with defaults and limits applied.
    ///
    /// # Errors
    ///
    /// The text of an error result for an over-long `document`.
    pub fn new(args: &BomArgs) -> Result<Self, String> {
        let document = document_arg(args.document.as_ref())?;
        let (offset, limit) = crate::render::clamp_page(
            args.offset,
            args.limit,
            BOM_ROW_LIMIT.0,
            BOM_ROW_LIMIT.1,
            usize::MAX,
        );
        let (_, max_occurrences) = crate::render::clamp_page(
            None,
            args.max_occurrences,
            BOM_READ_LIMIT.0,
            BOM_READ_LIMIT.1,
            0,
        );
        let levels = match args.levels {
            Some(LevelsArg::Top) => BomLevels::Top,
            Some(LevelsArg::All) | None => BomLevels::All,
        };
        Ok(Self {
            document,
            options: BomOptions { document: DocumentRef::Active, levels, max_occurrences },
            offset,
            limit,
            paths: args.paths.unwrap_or(false),
        })
    }
}

/// Run `se_bom` on `backend`: choose the document, then read the bill of materials.
///
/// # Errors
///
/// Any [`BackendError`] of the two calls.
pub fn fetch_bom(
    backend: &dyn Backend,
    request: &BomRequest,
) -> Result<Result<AssemblyRead<Bom>, String>, BackendError> {
    let document = match choose(backend, request.document.as_deref())? {
        Ok(document) => document,
        Err(text) => return Ok(Err(text)),
    };
    let options = BomOptions { document, ..request.options.clone() };
    backend.bom(&options).map(Ok)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn bom_line(row: &BomRow, paths: bool, same_name: usize) -> String {
    let mut line = format!("- {}: {}", shown_file(&row.file, paths), row.quantity);
    match row.assembly {
        Some(true) => line.push_str(", assembly"),
        Some(false) => {}
        None => line.push_str(", assembly unknown"),
    }
    if !paths && same_name > 1 {
        let _ = write!(
            line,
            ", one of {same_name} files with this name in different folders (`paths: true` \
             shows which)"
        );
    }
    line
}

/// `se_bom`: rows `offset..offset + limit` of `bom` (read with `levels` and a cap of
/// `max_occurrences`), as many as fit in `max_chars` with the header and the footer, which
/// always fit. The footer says what was left out, where to go on and what the read cost.
#[must_use]
pub fn bom(bom: &Bom, request: &BomRequest, max_chars: usize) -> String {
    let total = bom.rows.len();
    let offset = request.offset;
    let levels = match request.options.levels {
        BomLevels::Top => "top level only",
        BomLevels::All => "all levels",
    };
    let window: Vec<&BomRow> = bom.rows.iter().skip(offset).take(request.limit).collect();
    let title = format!(
        "Bill of materials of {}, {levels}: {total} distinct file{}",
        document_title(bom.document.as_deref(), bom.kind),
        plural(total)
    );
    let header = |shown: usize| {
        if total == 0 {
            format!("{title}.\n")
        } else if window.is_empty() {
            format!(
                "{title}; none at offset {offset} (offsets run from 0 to {}).\n",
                total.saturating_sub(1)
            )
        } else if offset == 0 && shown == total {
            format!("{title}:\n")
        } else {
            format!(
                "{title}; files {} to {} (offset {offset}):\n",
                offset.saturating_add(1),
                offset.saturating_add(shown)
            )
        }
    };
    let mut names: HashMap<String, usize> = HashMap::new();
    for row in &bom.rows {
        let key = file_name(&row.file).to_uppercase();
        let n = names.entry(key).or_insert(0);
        *n = n.saturating_add(1);
    }
    let rows: Vec<String> = window
        .iter()
        .map(|row| {
            let same = names.get(&file_name(&row.file).to_uppercase()).copied().unwrap_or(1);
            format!("{}\n", bom_line(row, request.paths, same))
        })
        .collect();
    let notes = notes(bom, request);
    let footer = |shown: usize| {
        let mut text = notes.clone();
        let next = offset.saturating_add(shown);
        if shown > 0 && next < total {
            let _ = writeln!(
                text,
                "More: files {} to {total} are not shown{}; call again with offset={next}.",
                next.saturating_add(1),
                if shown < rows.len() { " (this answer reached its size limit)" } else { "" }
            );
        }
        text.push_str(&stats_line(&bom.stats));
        text
    };
    let shown = fit(&header, &rows, max_chars, &footer);
    let mut out = header(shown);
    for row in rows.iter().take(shown) {
        out.push_str(row);
    }
    out.push_str(&footer(shown));
    out
}

/// What was left out of `bom` and why, one line each.
fn notes(bom: &Bom, request: &BomRequest) -> String {
    let mut text = String::new();
    if bom.skipped > 0 {
        let _ = writeln!(
            text,
            "Left out: {} occurrence{} marked reference only or not in reports, with what {} \
             contain{}.",
            bom.skipped,
            plural(bom.skipped),
            if bom.skipped == 1 { "it" } else { "they" },
            if bom.skipped == 1 { "s" } else { "" }
        );
    }
    if bom.unknown_quantity > 0 {
        let _ = writeln!(
            text,
            "Counted as 1: {} top-level occurrence{} whose quantity Solid Edge did not give.",
            bom.unknown_quantity,
            plural(bom.unknown_quantity)
        );
    }
    if bom.unreadable > 0 || bom.unknown_file > 0 {
        let _ = writeln!(
            text,
            "Not counted: {} occurrence{} Solid Edge did not return, {} whose file it did not \
             give.",
            bom.unreadable,
            plural(bom.unreadable),
            bom.unknown_file
        );
    }
    if bom.too_deep > 0 {
        let _ = writeln!(
            text,
            "Not expanded: {} sub-assembl{} deeper than {MAX_BOM_LEVELS} levels.",
            bom.too_deep,
            if bom.too_deep == 1 { "y" } else { "ies" }
        );
    }
    if !bom.complete {
        let _ = writeln!(
            text,
            "Incomplete: the read stopped after {} occurrences (`max_occurrences`, at most {}), \
             so these totals are partial.",
            request.options.max_occurrences, BOM_READ_LIMIT.1
        );
    }
    text
}

#[cfg(test)]
mod tests;
