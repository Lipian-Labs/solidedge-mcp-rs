// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_get`, `se_call` and `se_release`: their arguments ([`args`]), the check run on the
//! target's live type identity ([`check`]), and the text of their answers; `se_set` is in
//! [`set`].
//!
//! A value is shown with its kind ("integer 5", "text \"...\"", "object obj-1-1-2-1, type
//! Documents (library ...)"); an object is kept, and the answer says how to use and give back
//! its handle and how many handles are kept. By-reference outputs follow the value, one line
//! each by the parameter's name (`Outputs:`, then `- High = number 0.03`).

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::properties::iso_date;
use super::{MAX_NAME_CHARS, safe_text};
use crate::alerts::AlertsArg;
use crate::backend::generic::{
    CallKind, GenericAnswer, GenericOutcome, GenericOutput, GenericRequest, GenericValue,
    KeptObject, MAX_KEPT_HANDLES, ReleaseOutcome, ReleaseRequest,
};
use crate::backend::{Backend, BackendError};

pub mod args;
pub mod check;
pub mod set;

pub use check::Checker;

/// The most characters of a text value shown.
pub const MAX_TEXT_CHARS: usize = 2000;
/// The most items of an array shown.
pub const MAX_SHOWN_ITEMS: usize = 500;
/// What an output array's item lines start with.
const OUTPUT_ITEM_INDENT: &str = "  ";

/// Input of `se_get` and `se_call`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct InvokeArgs {
    /// What to read from or call on: "application", "active_document", or a handle such as
    /// "obj-1-1-2-1" that se_get or se_call returned.
    #[schemars(length(max = 64))]
    pub target: String,
    /// The member name, e.g. "Name" or "Item" (ASCII letters, digits and _).
    #[schemars(length(max = 128))]
    pub member: String,
    /// Positional arguments (default none, at most 32): booleans, integers, numbers, strings,
    /// {"handle": "obj-..."} for an object, {"missing": true} to leave an optional argument
    /// out, null for no object, an array of booleans, numbers or strings, or an array of
    /// object handles ([{"handle": "obj-..."}, ...]) for an array of objects. An input declared
    /// with a pointer (double*, BSTR*) takes a plain value. For an output parameter (se_call
    /// only) {"out": true}; for an in-out one {"out": true} or a start value.
    pub args: Option<Vec<serde_json::Value>>,
}

/// Input of `se_call`: the fields of [`InvokeArgs`] and `alerts` (`se_get` reads only, so it
/// does not take it).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct CallArgs {
    /// What to call on: "application", "active_document", or a handle such as "obj-1-1-2-1"
    /// that se_get or se_call returned.
    #[schemars(length(max = 64))]
    pub target: String,
    /// The method name, e.g. "Item" (ASCII letters, digits and _).
    #[schemars(length(max = 128))]
    pub member: String,
    /// Positional arguments (default none, at most 32): booleans, integers, numbers, strings,
    /// {"handle": "obj-..."} for an object, {"missing": true} to leave an optional argument
    /// out, null for no object, or an array of booleans, numbers or strings. For an output
    /// parameter {"out": true}; for an in-out one {"out": true} or a start value.
    pub args: Option<Vec<serde_json::Value>>,
    /// "off" turns Solid Edge's question dialogs off for this call only; they are turned back
    /// on when the call ends, whatever happens. "on" (the default) leaves them on.
    pub alerts: Option<AlertsArg>,
}

impl From<CallArgs> for InvokeArgs {
    fn from(call: CallArgs) -> Self {
        // `alerts` is the guard's (`crate::alerts`), which read it before the tool ran.
        let CallArgs { target, member, args, alerts: _ } = call;
        Self { target, member, args }
    }
}

/// Input of `se_release`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ReleaseArgs {
    /// The handles to give back (1 to 64), as se_get or se_call returned them.
    #[schemars(length(min = 1, max = 64))]
    pub handles: Option<Vec<String>>,
    /// true gives back every handle se_get and se_call keep.
    pub all: Option<bool>,
}

/// The checked request of `se_get` (`kind` get) or `se_call` (`kind` call).
///
/// # Errors
///
/// The text of an error result for a target, member or argument of the wrong form.
pub fn request(kind: CallKind, input: &InvokeArgs) -> Result<GenericRequest, String> {
    Ok(GenericRequest {
        kind,
        target: args::target(&input.target)?,
        member: args::member(&input.member)?,
        args: args::arguments(input.args.as_deref().unwrap_or_default())?,
    })
}

/// A kept object as shown.
fn object_text(object: &KeptObject) -> String {
    match &object.object_type {
        Some(t) => format!(
            "object {}, type {} (library {})",
            object.handle,
            safe_text(&t.name, MAX_NAME_CHARS),
            safe_text(&t.library, MAX_NAME_CHARS)
        ),
        None => format!("object {}, type unknown (it offers no type information)", object.handle),
    }
}

/// One value with its kind, on one line; an array only by its length. Also used by `se_items`.
pub(crate) fn value_text(value: &GenericValue) -> String {
    match value {
        GenericValue::Empty => "empty (no value)".to_owned(),
        GenericValue::Null => "null".to_owned(),
        GenericValue::Nothing => "nothing (no object)".to_owned(),
        GenericValue::Bool(b) => format!("boolean {b}"),
        GenericValue::Int(n) => format!("integer {n}"),
        GenericValue::Number(f) => format!("number {f}"),
        GenericValue::Text(t) => format!("text \"{}\"", safe_text(t, MAX_TEXT_CHARS)),
        GenericValue::Date(d) => match iso_date(*d) {
            Some(iso) => format!("date {iso}"),
            None => format!("date out of range (stored as {d})"),
        },
        GenericValue::Currency(c) => format!("currency {c}"),
        GenericValue::Decimal(d) => format!("decimal {d}"),
        GenericValue::ErrorCode(code) => format!("error code {code:#010X}"),
        GenericValue::Object(object) => object_text(object),
        GenericValue::Array(items) => format!("array of {} item(s)", items.len()),
    }
}

/// Whether `value` holds an object.
fn holds_object(value: &GenericValue) -> bool {
    match value {
        GenericValue::Object(_) => true,
        GenericValue::Array(items) => items.iter().any(holds_object),
        _ => false,
    }
}

/// An array's item lines, each starting with `indent`, cut at [`MAX_SHOWN_ITEMS`].
fn item_lines(out: &mut String, items: &[GenericValue], indent: &str) {
    for (at, item) in items.iter().take(MAX_SHOWN_ITEMS).enumerate() {
        let _ = writeln!(out, "{indent}- {}: {}", at.saturating_add(1), value_text(item));
    }
    let rest = items.len().saturating_sub(MAX_SHOWN_ITEMS);
    if rest > 0 {
        let _ = writeln!(out, "{indent}... and {rest} more item(s), not shown.");
    }
}

/// The value's lines: one, or an array's length and one line per item.
fn value_lines(out: &mut String, value: &GenericValue) {
    let _ = writeln!(out, "{}", value_text(value));
    if let GenericValue::Array(items) = value {
        item_lines(out, items, "");
    }
}

/// The outputs' lines: `Outputs:`, then one line each by the parameter's name (its position
/// when it has none), an array's items indented under it.
fn output_lines(out: &mut String, outputs: &[GenericOutput]) {
    if outputs.is_empty() {
        return;
    }
    let _ = writeln!(out, "Outputs:");
    for output in outputs {
        let name = if output.name.is_empty() {
            format!("argument {}", output.position.saturating_add(1))
        } else {
            safe_text(&output.name, MAX_NAME_CHARS)
        };
        let _ = writeln!(out, "- {name} = {}", value_text(&output.value));
        if let GenericValue::Array(items) = &output.value {
            item_lines(out, items, OUTPUT_ITEM_INDENT);
        }
    }
}

/// The text of a member's answer.
#[must_use]
pub fn answer_text(request: &GenericRequest, answer: &GenericAnswer) -> String {
    let t = &answer.target_type;
    let mut out = format!(
        "{}.{} (library {}) on {}:\n",
        safe_text(&t.name, MAX_NAME_CHARS),
        request.member,
        safe_text(&t.library, MAX_NAME_CHARS),
        request.target
    );
    value_lines(&mut out, &answer.value);
    output_lines(&mut out, &answer.outputs);
    let outputs_hold_object = answer.outputs.iter().any(|o| holds_object(&o.value));
    if holds_object(&answer.value) || outputs_hold_object {
        let _ = writeln!(
            out,
            "Kept: {} of {MAX_KEPT_HANDLES} handles. Pass a handle as `target`, or as \
             {{\"handle\": \"obj-...\"}} in `args`; se_release gives handles back.",
            answer.kept
        );
    }
    out
}

/// The text of `se_release`'s answer.
#[must_use]
pub fn release_text(request: &ReleaseRequest, released: usize, kept: usize) -> String {
    if released == 0 && *request == ReleaseRequest::All {
        return "No handles were kept; nothing to give back.\n".to_owned();
    }
    let plural = if released == 1 { "" } else { "s" };
    format!("Gave back {released} handle{plural}; {kept} still kept.\n")
}

/// `se_get` or `se_call`: the backend runs `checker` on the target's live type identity and
/// sends only when it passes. The inner `Err` is the text of an error result (a refusal).
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    checker: &Checker,
    request: &GenericRequest,
) -> Result<Result<String, String>, BackendError> {
    let outcome = backend.generic(request, &|object| checker.check(object))?;
    Ok(match outcome {
        GenericOutcome::Answered(answer) => Ok(answer_text(request, &answer)),
        GenericOutcome::Refused(refusal) => Err(refusal.to_string()),
    })
}

/// `se_release`. The inner `Err` is the text of an error result (a handle not kept).
///
/// # Errors
///
/// The backend's error.
pub fn release_answer(
    backend: &dyn Backend,
    request: &ReleaseRequest,
) -> Result<Result<String, String>, BackendError> {
    Ok(match backend.generic_release(request)? {
        ReleaseOutcome::Released { released, kept } => Ok(release_text(request, released, kept)),
        ReleaseOutcome::Refused(refusal) => Err(refusal.to_string()),
    })
}

#[cfg(test)]
mod tests;
