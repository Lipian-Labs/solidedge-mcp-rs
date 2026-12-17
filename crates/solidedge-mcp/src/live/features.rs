// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_features`: its arguments and the text of a [`FeatureList`]. The document is chosen by
//! [`resolve`](super::properties::resolve), as for every tool that reads one document.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::properties::{document_label, fit, more_line, not_read, plural, quoted, range, resolve};
use super::selection::{RAW_NOTE, is_raw, type_text};
use crate::backend::features::{FeatureInfo, FeatureList, FeatureStatus, ModelingMode};
use crate::backend::properties::{DocumentRead, Page};
use crate::backend::{Backend, BackendError};

/// `se_features` features per call: default and maximum.
pub const FEATURE_LIMIT: (usize, usize) = (200, 1000);
/// What `se_features` reads, for its wrong-kind error.
const WORKS_ON: &str = "part and sheet metal documents (their ordered feature list; \
                        synchronous part and sheet metal documents are not read)";

/// Input of `se_features`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct FeaturesArgs {
    /// The part or sheet metal document: its name as se_documents lists it (whole, ignoring
    /// case) or its full path; leave it out for the active document.
    #[schemars(length(max = 2048))]
    pub document: Option<String>,
    /// The most features to list (default 200, at most 1000).
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
    /// The first one to list, 0-based (default 0); the answer says which offset gets the next.
    pub offset: Option<u32>,
}

/// One feature as a line, its position 1-based, with the flags it answered.
fn feature_line(info: &FeatureInfo) -> String {
    let at = info.position.saturating_add(1);
    if !info.read {
        return format!("- {at} (Solid Edge did not return this feature)\n");
    }
    let mut line =
        format!("- {at} {}: {}", quoted(info.name.as_ref()), type_text(info.type_number));
    let mut flag = |text: &str| {
        line.push_str(", ");
        line.push_str(text);
    };
    if info.suppressed == Some(true) || info.status == Some(FeatureStatus::Suppressed) {
        flag("suppressed");
    }
    match info.status {
        Some(FeatureStatus::Failed) => flag("failed"),
        Some(FeatureStatus::Warned) => flag("warning"),
        Some(FeatureStatus::RolledBack) => flag("rolled back"),
        Some(FeatureStatus::Other(n)) => flag(&format!("status {n}")),
        Some(FeatureStatus::Ok | FeatureStatus::Suppressed) | None => {}
    }
    match info.mode {
        Some(ModelingMode::Synchronous) => flag("synchronous"),
        Some(ModelingMode::Other(n)) => flag(&format!("modeling mode {n}")),
        Some(ModelingMode::Ordered) | None => {}
    }
    line.push('\n');
    line
}

/// `se_features`: the features of `read` (a window of the list, in tree order), as many as
/// fit in `max_chars` with the header and the footer, which always fit. The footer says where
/// to go on (after the last row shown), how many rows shown Solid Edge did not return and how
/// many did not answer their status.
///
/// # Errors
///
/// The text of an error result when nothing was read (no active document, wrong kind).
pub fn features(read: &DocumentRead<FeatureList>, max_chars: usize) -> Result<String, String> {
    if let Some(text) = not_read(read, "se_features", WORKS_ON) {
        return Err(text);
    }
    let DocumentRead::Read { document, data } = read else {
        return Err("Nothing was read.".to_owned());
    };
    let doc = document_label(document);
    let total = data.total;
    if total == 0 {
        return Ok(format!("{doc} has no features in its feature list.\n"));
    }
    let offset = data.offset;
    if data.items.is_empty() {
        return Ok(format!(
            "{doc} has {total} feature{}; none at offset {offset} (offsets run from 0 to {}).\n",
            plural(total),
            total.saturating_sub(1)
        ));
    }
    let rows: Vec<String> = data.items.iter().map(feature_line).collect();
    let header = |shown: usize| {
        format!(
            "Features of {doc}: {total} in tree order{}\n",
            range("feature", "features", offset, offset.saturating_add(shown), total)
        )
    };
    let footer = |shown: usize, cut: bool| {
        let mut text = more_line("features", offset.saturating_add(shown), total, cut);
        let rows = data.items.iter().take(shown);
        let unread = rows.clone().filter(|i| !i.read).count();
        if unread > 0 {
            let _ = writeln!(
                text,
                "{unread} feature{} shown could not be read; each keeps its place.",
                plural(unread)
            );
        }
        let silent = rows.clone().filter(|i| i.read && i.status.is_none()).count();
        if silent > 0 {
            let _ = writeln!(
                text,
                "{silent} entr{} shown did not answer a status (failed, warning, rolled back and \
                 suppressed are shown only when answered).",
                if silent == 1 { "y" } else { "ies" }
            );
        }
        if rows.clone().any(|i| is_raw(i.type_number)) {
            text.push_str(RAW_NOTE);
        }
        text
    };
    Ok(fit(&header, &rows, &footer, max_chars))
}

/// The feature list of the document `document` names (or the active one), rendered within
/// `max_chars`. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    document: Option<&str>,
    page: Page,
    max_chars: usize,
) -> Result<Result<String, String>, BackendError> {
    let target = match resolve(backend, document)? {
        Ok(target) => target,
        Err(text) => return Ok(Err(text)),
    };
    let read = backend.features(&target, page)?;
    Ok(features(&read, max_chars))
}

#[cfg(test)]
mod tests;
