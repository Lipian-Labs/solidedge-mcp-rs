// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_bom`: its arguments and the text of a [`Bom`].

use std::collections::HashMap;
use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::occurrences::{MAX_REASON_CHARS, WORKS_ON, shown_file, stats_line};
use super::properties::{document_label, fit, more_line, not_read, plural, range, resolve};
use super::safe_text;
use crate::backend::{
    Backend, BackendError, Bom, BomLevels, BomOptions, BomRow, DocumentRead, MAX_BOM_LEVELS,
    Suppressed, file_name,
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

/// One request of `se_bom`, checked (the document is chosen apart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BomRequest {
    /// What to read.
    pub options: BomOptions,
    /// The first row to show.
    pub offset: usize,
    /// The most rows to show.
    pub limit: usize,
    /// Whether to show full paths.
    pub paths: bool,
}

impl BomRequest {
    /// The request `args` make, with defaults and limits applied; `document` is not looked at.
    #[must_use]
    pub fn new(args: &BomArgs) -> Self {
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
        Self {
            options: BomOptions { levels, max_occurrences },
            offset,
            limit,
            paths: args.paths.unwrap_or(false),
        }
    }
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

/// The footer line every bill of materials carries: how its totals are made, which rests on
/// `Occurrence.Quantity` being a per-occurrence multiplier (not yet seen on a real assembly).
pub const QUANTITY_NOTE: &str = "Totals: each top-level occurrence's Quantity multiplies \
                                 everything in its subtree; each sub-occurrence counts once.\n";

/// `se_bom`: rows `offset..offset + limit` of `read` (read as `request` asked), as many as fit
/// in `max_chars` with the header and the footer, which always fit. The footer says what was
/// left out, how the totals are made, where to go on (after the last row shown) and what the
/// read cost.
///
/// # Errors
///
/// The text of an error result when nothing was read (no active document, wrong kind).
pub fn bom(
    read: &DocumentRead<Bom>,
    request: &BomRequest,
    max_chars: usize,
) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_bom", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data: bom } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let total = bom.rows.len();
    let offset = request.offset;
    let levels = match request.options.levels {
        BomLevels::Top => "top level only",
        BomLevels::All => "all levels",
    };
    let window: Vec<&BomRow> = bom.rows.iter().skip(offset).take(request.limit).collect();
    let title = format!(
        "Bill of materials of {}, {levels}: {total} distinct file{}",
        document_label(document),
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
        } else {
            let end = offset.saturating_add(shown);
            format!("{title}{}:\n", range("file", "files", offset, end, total))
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
    let footer = |shown: usize, cut: bool| {
        let mut text = notes.clone();
        if shown > 0 {
            text.push_str(&more_line("files", offset.saturating_add(shown), total, cut));
        }
        text.push_str(&stats_line(&bom.stats));
        text
    };
    Ok(fit(&header, &rows, &footer, max_chars))
}

/// "Left out: ..." for the occurrences `bom` skipped and the suppressed ones (decision 22),
/// or nothing when there are none; a line saying the suppressed ones could not be counted.
fn left_out(bom: &Bom) -> String {
    let mut parts = Vec::new();
    if bom.skipped > 0 {
        parts.push(format!(
            "{} occurrence{} marked reference only or not in reports, with what {} contain{}",
            bom.skipped,
            plural(bom.skipped),
            if bom.skipped == 1 { "it" } else { "they" },
            if bom.skipped == 1 { "s" } else { "" }
        ));
    }
    let suppressed = bom.suppressed.count().unwrap_or(0);
    if suppressed > 0 {
        let them = if suppressed == 1 { "it" } else { "them" };
        parts.push(format!("{suppressed} suppressed (se_occurrences names {them})"));
    }
    let mut text = String::new();
    if !parts.is_empty() {
        let _ = writeln!(text, "Left out: {}.", parts.join("; "));
    }
    if let Suppressed::Unknown { reason } = &bom.suppressed {
        let _ = writeln!(
            text,
            "Suppressed occurrences could not be counted ({}).",
            safe_text(reason, MAX_REASON_CHARS)
        );
    }
    text
}

/// What was left out of `bom` and why, one line each, and how the totals are made.
fn notes(bom: &Bom, request: &BomRequest) -> String {
    let mut text = left_out(bom);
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
    if !bom.rows.is_empty() {
        text.push_str(QUANTITY_NOTE);
    }
    text
}

/// The bill of materials of the assembly `document` names (or the active one), rendered
/// within `max_chars`. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    request: &BomRequest,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    let read = backend.bom(&target, &request.options)?;
    Ok(bom(&read, request, max_chars))
}

#[cfg(test)]
mod tests;
