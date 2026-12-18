// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_items` (issue #90): its arguments, the check run on live types ([`check`]), and the text
//! of its answer, in the generic tools' style:
//!
//! ```text
//! Lines (library DemoLib) on object obj-1-1-1-1: 12 items; showing 1 to 12.
//! - 1: Line (library DemoLib), Name = text "Line 1"
//! Next: se_items with start 13 shows more.
//! ```
//!
//! A property the index does not have for an item's type says "not on this type"; a read that
//! failed says "failed" with Solid Edge's short reason. With `keep`, each line starts with the
//! item's handle. A listing that stopped early ends with the reason.

use std::fmt::Write as _;

use schemars::JsonSchema;
use se_com::automation::MAX_NAME_LEN;
use serde::Deserialize;

use super::generic::{args, value_text};
use super::{MAX_NAME_CHARS, safe_text};
use crate::backend::generic::MAX_KEPT_HANDLES;
use crate::backend::generic::items::{
    Cell, DEFAULT_LIMIT, DEFAULT_PROPERTY, DEFAULT_START, ItemEntry, ItemsListing, ItemsOutcome,
    ItemsSpec, ListedObject, MAX_LIMIT, MAX_PROPERTIES,
};
use crate::backend::{Backend, BackendError};

pub mod check;

pub use check::ItemsChecker;

/// The most characters of a failed read's reason shown.
pub const MAX_REASON_CHARS: usize = 300;

/// Input of `se_items`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ItemsArgs {
    /// The collection: "application", "active_document", or a handle such as "obj-1-1-2-1"
    /// that se_get or se_call returned.
    #[schemars(length(max = 64))]
    pub target: String,
    /// The first item to list, 1-based (default 1).
    #[schemars(range(min = 1))]
    pub start: Option<u32>,
    /// The most items to list (default 20, at most 100).
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// The properties read on each item (default ["Name"], at most 5); one the index does not
    /// have for an item's type is shown as not on this type.
    #[schemars(length(max = 5))]
    pub properties: Option<Vec<String>>,
    /// true keeps each listed item as a handle, like se_get's objects (at most 64 kept in all).
    pub keep: Option<bool>,
}

/// The property names: [`DEFAULT_PROPERTY`] when none are given, at most [`MAX_PROPERTIES`],
/// each a member name, repeats dropped (ignoring ASCII case).
fn properties(names: Option<&[String]>) -> Result<Vec<String>, String> {
    let Some(names) = names else {
        return Ok(vec![DEFAULT_PROPERTY.to_owned()]);
    };
    if names.len() > MAX_PROPERTIES {
        return Err(format!(
            "`properties` holds {} names; at most {MAX_PROPERTIES} are read on each item.",
            names.len()
        ));
    }
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let name = args::member(name).map_err(|_| {
            format!(
                "\"{}\" in `properties` is not a property name: give 1 to {MAX_NAME_LEN} ASCII \
                 letters, digits and _, not starting with a digit.",
                safe_text(name, MAX_NAME_CHARS)
            )
        })?;
        if !out.iter().any(|seen| seen.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    }
    Ok(out)
}

/// The checked request of `se_items`. `start` below 1 is read as 1 and `limit` is held to 1 to
/// [`MAX_LIMIT`].
///
/// # Errors
///
/// The text of an error result for a target or property name of the wrong form, or too many
/// properties.
pub fn spec(input: &ItemsArgs) -> Result<ItemsSpec, String> {
    let target = args::target(&input.target)?;
    let properties = properties(input.properties.as_deref())?;
    let start = input.start.map_or(DEFAULT_START, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let limit = input.limit.map_or(DEFAULT_LIMIT, |n| usize::try_from(n).unwrap_or(MAX_LIMIT));
    Ok(ItemsSpec {
        target,
        start: start.max(DEFAULT_START),
        limit: limit.clamp(1, MAX_LIMIT),
        properties,
        keep: input.keep == Some(true),
    })
}

/// "1 item" or "N items".
fn items(n: usize) -> String {
    if n == 1 { "1 item".to_owned() } else { format!("{n} items") }
}

/// A failed read's reason, made safe and cut.
fn reason(text: &str) -> String {
    safe_text(text, MAX_REASON_CHARS)
}

/// One cell as shown.
fn cell_text(cell: &Cell) -> String {
    match cell {
        Cell::Value(value) => value_text(value),
        Cell::NotOnType => "not on this type".to_owned(),
        Cell::Failed(why) => format!("failed ({})", reason(why)),
    }
}

/// An item object as shown: its handle when kept, its type, then each property.
fn object_text(names: &[String], object: &ListedObject) -> String {
    let mut out = String::new();
    if let Some(handle) = &object.handle {
        let _ = write!(out, "object {handle}, ");
    }
    let Some(t) = &object.object_type else {
        out.push_str("type unknown (it offers no type information), so no property was read");
        return out;
    };
    let _ = write!(
        out,
        "{} (library {})",
        safe_text(&t.name, MAX_NAME_CHARS),
        safe_text(&t.library, MAX_NAME_CHARS)
    );
    for (name, cell) in names.iter().zip(&object.cells) {
        let _ = write!(out, ", {name} = {}", cell_text(cell));
    }
    out
}

/// One item's line, after its index.
fn entry_text(names: &[String], entry: &ItemEntry) -> String {
    match entry {
        ItemEntry::Object(object) => object_text(names, object),
        ItemEntry::NotAnObject(value) => format!("not an object: {}", value_text(value)),
        ItemEntry::Failed(why) => format!("could not be read ({})", reason(why)),
    }
}

/// The first line: the collection, the target, the count and the range.
fn header(spec: &ItemsSpec, listing: &ItemsListing) -> String {
    let t = &listing.collection;
    let shown = if listing.range.len == 0 {
        "nothing to show".to_owned()
    } else {
        format!("showing {}", listing.range)
    };
    format!(
        "{} (library {}) on {}: {}; {shown}.\n",
        safe_text(&t.name, MAX_NAME_CHARS),
        safe_text(&t.library, MAX_NAME_CHARS),
        spec.target,
        items(listing.count)
    )
}

/// Whether the listing kept any item.
fn kept_any(listing: &ItemsListing) -> bool {
    let kept = |entry: &ItemEntry| matches!(entry, ItemEntry::Object(o) if o.handle.is_some());
    listing.items.iter().any(|item| kept(&item.entry))
}

/// The text of a listing.
#[must_use]
pub fn listing_text(spec: &ItemsSpec, listing: &ItemsListing) -> String {
    let mut out = header(spec, listing);
    for item in &listing.items {
        let _ = writeln!(out, "- {}: {}", item.index, entry_text(&spec.properties, &item.entry));
    }
    if let Some(error) = &listing.stopped {
        let planned = listing.range.len;
        let read = listing.items.len();
        let _ = writeln!(out, "Stopped after {read} of {planned} items: {error}");
    }
    if kept_any(listing) {
        let _ = writeln!(
            out,
            "Kept: {} of {MAX_KEPT_HANDLES} handles. Pass a handle as `target`, or as \
             {{\"handle\": \"obj-...\"}} in `args`; se_release gives handles back.",
            listing.kept
        );
    }
    if let Some(next) = listing.next_start() {
        let _ = writeln!(out, "Next: se_items with start {next} shows more.");
    }
    out
}

/// `se_items`: the backend runs `checker` on the live types and sends only what passes. The
/// inner `Err` is the text of an error result (a refusal).
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    checker: &ItemsChecker,
    spec: &ItemsSpec,
) -> Result<Result<String, String>, BackendError> {
    Ok(match backend.generic_items(spec, checker)? {
        ItemsOutcome::Listed(listing) => Ok(listing_text(spec, &listing)),
        ItemsOutcome::Refused(refusal) => Err(refusal.to_string()),
    })
}

#[cfg(test)]
mod tests;
