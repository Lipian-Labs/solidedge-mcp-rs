// SPDX-License-Identifier: MIT OR Apache-2.0
//! One line of the audit log, the call's arguments in short, and how a call ended.
//!
//! A line is one JSON object followed by one newline. `serde_json` escapes every control
//! character inside strings (a newline becomes `\n`), so nothing a client sends can start a new
//! line. The arguments are only what the client sent, shortened: strings cut at
//! [`MAX_ARG_CHARS`] characters, lists and objects cut at [`MAX_ARG_ITEMS`] entries with a count
//! of the rest, containers deeper than [`MAX_ARG_DEPTH`] levels replaced by a note, and the
//! whole value replaced by a note when it is still over [`MAX_ARGS_BYTES`] bytes.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::server::LINKS_REPOINT_TOOL;

/// The most characters of a string argument (or an object key) kept.
pub(crate) const MAX_ARG_CHARS: usize = 200;
/// The most entries of a list or an object kept; the rest are counted.
pub(crate) const MAX_ARG_ITEMS: usize = 32;
/// How many levels of lists and objects are kept; deeper ones are replaced by a note.
pub(crate) const MAX_ARG_DEPTH: usize = 6;
/// The most bytes the shortened arguments may take in a line; over it they are left out.
pub(crate) const MAX_ARGS_BYTES: usize = 8192;
/// The most characters kept of the first line of the tool's answer.
pub(crate) const MAX_TEXT_CHARS: usize = 300;
/// The key that counts the entries left out of an object.
const MORE_KEY: &str = "...";
/// The tools whose input has a `dry_run` flag and that send nothing when it is true. Only these
/// are recorded as a dry run for `dry_run: true`: a tool without the flag ignores it and does the
/// real thing. `tests/live_audit.rs` checks this list against the tools' input schemas.
pub const DRY_RUN_TOOLS: [&str; 15] = [
    "se_part_new",
    "se_plane",
    "se_sketch",
    "se_extrude",
    "se_revolve",
    "se_cut_extrude",
    "se_cut_revolve",
    "se_hole",
    "se_sweep",
    "se_variable_set",
    "se_feature_suppress",
    "se_drawing",
    "se_save",
    "se_export",
    "se_set",
];
/// The tools that are a dry run unless `apply` is true.
pub const APPLY_GATED_TOOLS: [&str; 1] = [LINKS_REPOINT_TOOL];

/// Which line of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    /// Written before the tool runs.
    Start,
    /// Written after it answered.
    End,
}

/// How a call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    /// The tool answered normally.
    Done,
    /// The arguments asked for a dry run and the tool answered normally.
    DryRun,
    /// The arguments did not fit the tool's input, so the tool never ran.
    Refused,
    /// The tool answered an error result: refused before anything was sent, or failed after;
    /// the wrapper cannot tell which.
    Error,
}

/// How a call ended, for its end line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ending {
    /// The outcome.
    pub(crate) outcome: Outcome,
    /// The first line of the answer, cut at [`MAX_TEXT_CHARS`] characters.
    pub(crate) text: String,
}

impl Ending {
    /// The ending with `outcome` and the first line of `answer`.
    pub(crate) fn new(outcome: Outcome, answer: &str) -> Self {
        let first = answer.lines().next().unwrap_or("");
        Self { outcome, text: cut(first, MAX_TEXT_CHARS) }
    }
}

/// One line, in the order its fields are written. The end line adds `outcome`, `ms` and `text`.
#[derive(Debug, Serialize)]
pub(crate) struct Line<'a> {
    /// When the line was written, ISO 8601 UTC.
    pub(crate) ts: String,
    /// Start or end.
    pub(crate) phase: Phase,
    /// The call's number in this server process, shared by its two lines.
    pub(crate) id: u64,
    /// The server's process id.
    pub(crate) pid: u32,
    /// The tool.
    pub(crate) tool: &'a str,
    /// The permission mode.
    pub(crate) mode: &'a str,
    /// The arguments in short ([`short_args`]).
    pub(crate) args: &'a Value,
    /// How the call ended (end line only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) outcome: Option<Outcome>,
    /// How long the call took in milliseconds (end line only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ms: Option<u64>,
    /// The first line of the answer (end line only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) text: Option<&'a str>,
}

/// `line` as JSON followed by one newline: the bytes written with one `write_all`.
pub(crate) fn encode(line: &Line<'_>) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = serde_json::to_vec(line)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// The arguments in short, or a note in their place when even the short form is over
/// [`MAX_ARGS_BYTES`] bytes.
pub(crate) fn short_args(args: &Map<String, Value>) -> Value {
    let short = shorten_map(args, 0);
    let bytes = serde_json::to_vec(&short).map_or(usize::MAX, |encoded| encoded.len());
    if bytes > MAX_ARGS_BYTES {
        return Value::String(format!(
            "(left out: {bytes} bytes even in short, over the {MAX_ARGS_BYTES}-byte cap)"
        ));
    }
    short
}

/// Whether the arguments ask for a dry run of a tool that has one: `apply` not true for
/// [`APPLY_GATED_TOOLS`], `dry_run: true` for [`DRY_RUN_TOOLS`], never for any other tool.
pub(crate) fn is_dry_run(tool: &str, args: &Map<String, Value>) -> bool {
    let set = |name: &str| args.get(name).and_then(Value::as_bool) == Some(true);
    if APPLY_GATED_TOOLS.contains(&tool) {
        !set("apply")
    } else {
        DRY_RUN_TOOLS.contains(&tool) && set("dry_run")
    }
}

/// `text` cut at `max` characters, with a note giving its full length when cut.
pub(crate) fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        None => text.to_owned(),
        Some((end, _)) => format!(
            "{}... ({} characters in all)",
            text.get(..end).unwrap_or_default(),
            text.chars().count()
        ),
    }
}

/// One value in short, `depth` levels of lists and objects down.
fn shorten(value: &Value, depth: usize) -> Value {
    match value {
        Value::String(text) => Value::String(cut(text, MAX_ARG_CHARS)),
        Value::Array(items) => shorten_list(items, depth),
        Value::Object(map) => shorten_map(map, depth),
        Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
    }
}

/// A list in short: its first [`MAX_ARG_ITEMS`] items, then `"... N more"`.
fn shorten_list(items: &[Value], depth: usize) -> Value {
    if depth >= MAX_ARG_DEPTH {
        return too_deep();
    }
    let inner = depth.saturating_add(1);
    let mut out: Vec<Value> =
        items.iter().take(MAX_ARG_ITEMS).map(|item| shorten(item, inner)).collect();
    let dropped = items.len().saturating_sub(MAX_ARG_ITEMS);
    if dropped > 0 {
        out.push(Value::String(format!("... {dropped} more")));
    }
    Value::Array(out)
}

/// An object in short: its first [`MAX_ARG_ITEMS`] entries, then `"...": "N more"`.
fn shorten_map(map: &Map<String, Value>, depth: usize) -> Value {
    if depth >= MAX_ARG_DEPTH {
        return too_deep();
    }
    let inner = depth.saturating_add(1);
    let mut out = Map::new();
    for (key, value) in map.iter().take(MAX_ARG_ITEMS) {
        out.insert(cut(key, MAX_ARG_CHARS), shorten(value, inner));
    }
    let dropped = map.len().saturating_sub(MAX_ARG_ITEMS);
    if dropped > 0 {
        out.insert(MORE_KEY.to_owned(), Value::String(format!("{dropped} more")));
    }
    Value::Object(out)
}

/// The note that replaces a list or object nested too deep.
fn too_deep() -> Value {
    Value::String(format!("(nested deeper than {MAX_ARG_DEPTH} levels)"))
}

#[cfg(test)]
mod tests;
