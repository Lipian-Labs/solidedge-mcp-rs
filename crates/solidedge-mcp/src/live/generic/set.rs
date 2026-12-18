// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_set`: its arguments, and the text of its answer.
//!
//! The answer names the property and the target, says whether the value took, and gives the
//! value before, the value sent and the value read back, one line each:
//!
//! ```text
//! Gear.Ratio (library DemoLib) on object obj-1-1-1-1: set.
//! - before: number 2
//! - sent: integer 3
//! - now: number 3
//! ```
//!
//! A value that reads back as something else is an error result: Solid Edge can take a value
//! that is not valid with no error and no change. An object is shown by its type only and is
//! never kept, so no equality is claimed for it.

use schemars::JsonSchema;
use serde::Deserialize;

use super::args;
use super::{Checker, MAX_TEXT_CHARS, value_text};
use crate::alerts::AlertsArg;
use crate::backend::generic::set::took;
use crate::backend::generic::{
    GenericArg, GenericTarget, GenericValue, Reading, Scalar, SetAnswer, SetOutcome, SetRefusal,
    SetRequest,
};
use crate::backend::{Backend, BackendError};
use crate::live::{MAX_NAME_CHARS, safe_text};

/// Input of `se_set`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SetArgs {
    /// What to write to: "application", "active_document", or a handle such as "obj-1-1-2-1"
    /// that se_get or se_call returned.
    #[schemars(length(max = 64))]
    pub target: String,
    /// The property name, e.g. "Value" (ASCII letters, digits and _).
    #[schemars(length(max = 128))]
    pub member: String,
    /// The new value, of the property's declared type: a boolean, an integer, a number, a
    /// string, {"handle": "obj-..."} for an object, or null for no object. No arrays.
    // Without `deserialize_with` serde reads a missing value as null, which would clear an
    // object property; with it a missing value is an error.
    #[serde(deserialize_with = "given")]
    pub value: serde_json::Value,
    /// true checks everything and reads the current value, and writes nothing.
    pub dry_run: Option<bool>,
    /// "off" turns Solid Edge's question dialogs off for this call only; they are turned back
    /// on when the call ends, whatever happens. "on" (the default) leaves them on.
    pub alerts: Option<AlertsArg>,
}

/// A value that must be in the input, even as null.
fn given<'de, D: serde::Deserializer<'de>>(input: D) -> Result<serde_json::Value, D::Error> {
    serde_json::Value::deserialize(input)
}

/// The checked request of `se_set`.
///
/// # Errors
///
/// The text of an error result for a target, member or value of the wrong form.
pub fn request(input: &SetArgs) -> Result<SetRequest, String> {
    Ok(SetRequest {
        target: args::target(&input.target)?,
        member: args::member(&input.member)?,
        value: args::value(&input.value)?,
        dry_run: input.dry_run == Some(true),
    })
}

/// A plain value as a value read.
fn scalar_value(value: &Scalar) -> GenericValue {
    match value {
        Scalar::Bool(b) => GenericValue::Bool(*b),
        Scalar::Int(n) => GenericValue::Int(*n),
        Scalar::Number(f) => GenericValue::Number(*f),
        Scalar::Text(t) => GenericValue::Text(t.clone()),
    }
}

/// The value sent, with its kind.
fn sent_text(value: &GenericArg) -> String {
    match value {
        GenericArg::Scalar(plain) => value_text(&scalar_value(plain)),
        GenericArg::Handle(handle) => format!("object {handle}"),
        GenericArg::Null => value_text(&GenericValue::Nothing),
        other => other.kind_word().to_owned(),
    }
}

/// A value read, with its kind.
fn reading_text(reading: &Reading) -> String {
    match reading {
        Reading::Value(value) => value_text(value),
        Reading::Object(Some(t)) => format!(
            "an object of type {} (library {})",
            safe_text(&t.name, MAX_NAME_CHARS),
            safe_text(&t.library, MAX_NAME_CHARS)
        ),
        Reading::Object(None) => "an object (it offers no type information)".to_owned(),
        Reading::NotReadable => "cannot be read (the property has no get accessor)".to_owned(),
        Reading::Failed(cause) => {
            format!("could not be read ({})", safe_text(cause, MAX_TEXT_CHARS))
        }
    }
}

/// Why nothing is said of whether the value took, after "set".
fn unchecked(now: &Reading) -> &'static str {
    match now {
        Reading::Object(_) => "; an object was sent, so the object read back is not compared",
        Reading::NotReadable => "; the property cannot be read, so the value was not checked",
        Reading::Value(_) | Reading::Failed(_) => {
            ", but reading it back failed, so the value was not checked"
        }
    }
}

/// The text of `se_set`'s answer; `Err` (an error result) when the value read back shows that
/// the value sent did not take.
///
/// # Errors
///
/// The text of the error result.
pub fn answer_text(request: &SetRequest, answer: &SetAnswer) -> Result<String, String> {
    let t = &answer.target_type;
    let head = format!(
        "{}.{} (library {}) on {}",
        safe_text(&t.name, MAX_NAME_CHARS),
        request.member,
        safe_text(&t.library, MAX_NAME_CHARS),
        request.target
    );
    let (before, sent) = (reading_text(&answer.before), sent_text(&request.value));
    let Some(now) = &answer.now else {
        return Ok(format!(
            "Dry run: {head}: nothing was sent.\n- now: {before}\n- would send: {sent}\n"
        ));
    };
    let read = reading_text(now);
    let lines = format!("- before: {before}\n- sent: {sent}\n- now: {read}\n");
    match took(&request.value, now) {
        Some(true) => Ok(format!("{head}: set.\n{lines}")),
        Some(false) => Err(format!(
            "{head}: not set. Solid Edge accepted the call but the property reads back as \
             {read}.\n{lines}"
        )),
        None => Ok(format!("{head}: set{}.\n{lines}", unchecked(now))),
    }
}

/// `se_set`: the backend runs `checker` on the target's live type identity and reads and puts
/// only when it passes. The inner `Err` is the text of an error result (a refusal, or a value
/// that did not take).
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    checker: &Checker,
    request: &SetRequest,
) -> Result<Result<String, String>, BackendError> {
    if request.target == GenericTarget::Application {
        let member = request.member.clone();
        return Ok(Err(SetRefusal::ApplicationTarget { member }.to_string()));
    }
    let outcome = backend.generic_set(request, &|object| checker.check_set(object))?;
    Ok(match outcome {
        SetOutcome::Done(answer) => answer_text(request, &answer),
        SetOutcome::Refused(refusal) => Err(refusal.to_string()),
    })
}

#[cfg(test)]
mod tests;
