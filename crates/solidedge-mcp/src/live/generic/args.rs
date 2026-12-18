// SPDX-License-Identifier: MIT OR Apache-2.0
//! The arguments of `se_get`, `se_call`, `se_release` and `se_set` from their JSON, checked
//! before anything else: the target's form, the member name's form (the rule of `se_com`), and each
//! positional argument's shape and size. An array holds plain values only, or object handles
//! only; which a parameter takes is checked later, against the index. Every refusal is a
//! sentence naming what to change.

use se_com::automation::{MAX_ARGUMENTS, MAX_NAME_LEN};
use serde_json::Value;

use super::ReleaseArgs;
use crate::backend::generic::{
    GenericArg, GenericTarget, HandleText, MAX_ARG_ARRAY_ITEMS, MAX_ARG_TEXT_CHARS,
    MAX_RELEASE_HANDLES, ReleaseRequest, Scalar,
};
use crate::live::{MAX_NAME_CHARS, safe_text};

/// The target word for the application object.
pub const APPLICATION: &str = "application";
/// The target word for the active document.
pub const ACTIVE_DOCUMENT: &str = "active_document";

/// What `target` names.
///
/// # Errors
///
/// A sentence when it is neither word nor a handle's text.
pub fn target(text: &str) -> Result<GenericTarget, String> {
    let text = text.trim();
    if text == APPLICATION {
        return Ok(GenericTarget::Application);
    }
    if text == ACTIVE_DOCUMENT {
        return Ok(GenericTarget::ActiveDocument);
    }
    HandleText::parse(text).map(GenericTarget::Handle).ok_or_else(|| {
        format!(
            "`target` must be \"{APPLICATION}\", \"{ACTIVE_DOCUMENT}\" or a handle such as \
             obj-1-1-2-1 that se_get or se_call returned; \"{}\" is none of them.",
            safe_text(text, MAX_NAME_CHARS)
        )
    })
}

/// The member name, trimmed: 1 to [`MAX_NAME_LEN`] ASCII letters, digits and `_`, not starting
/// with a digit.
///
/// # Errors
///
/// A sentence when it does not have that form.
pub fn member(text: &str) -> Result<String, String> {
    let name = text.trim();
    let starts_well = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let only_word = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if starts_well && only_word && name.len() <= MAX_NAME_LEN {
        return Ok(name.to_owned());
    }
    Err(format!(
        "`member` must be one member name: 1 to {MAX_NAME_LEN} ASCII letters, digits and _, not \
         starting with a digit (no dots, spaces or brackets); \"{}\" is not.",
        safe_text(name, MAX_NAME_CHARS)
    ))
}

/// A string argument within [`MAX_ARG_TEXT_CHARS`].
fn text(value: &str, at: usize) -> Result<Scalar, String> {
    let chars = value.chars().count();
    if chars > MAX_ARG_TEXT_CHARS {
        return Err(format!(
            "Argument {at} is a string of {chars} characters; at most {MAX_ARG_TEXT_CHARS} are \
             taken."
        ));
    }
    Ok(Scalar::Text(value.to_owned()))
}

/// A boolean, number or string; `None` for anything else.
fn scalar(value: &Value, at: usize) -> Option<Result<Scalar, String>> {
    match value {
        Value::Bool(b) => Some(Ok(Scalar::Bool(*b))),
        Value::Number(n) => {
            n.as_i64().map(Scalar::Int).or_else(|| n.as_f64().map(Scalar::Number)).map(Ok)
        }
        Value::String(s) => Some(text(s, at)),
        _ => None,
    }
}

/// Whether `item` is written as an object handle, `{"handle": ...}`.
fn is_handle(item: &Value) -> bool {
    matches!(item, Value::Object(fields) if fields.len() == 1 && fields.contains_key("handle"))
}

/// The refusal of an array that holds object handles beside other items.
fn mixed(at: usize) -> String {
    format!(
        "Argument {at} is an array mixing object handles with other items; an array of objects \
         takes only object handles ({{\"handle\": \"obj-...\"}}), with no null items."
    )
}

/// An array argument of object handles, each of the form `{"handle": "obj-..."}`.
fn object_array(items: &[Value], at: usize) -> Result<GenericArg, String> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(fields) = item else {
            return Err(mixed(at));
        };
        match object(fields, at)? {
            GenericArg::Handle(handle) => out.push(handle),
            _ => return Err(mixed(at)),
        }
    }
    Ok(GenericArg::ObjectArray(out))
}

/// An array argument within [`MAX_ARG_ARRAY_ITEMS`]: of plain values, or of object handles
/// when it holds one.
fn array(items: &[Value], at: usize) -> Result<GenericArg, String> {
    if items.len() > MAX_ARG_ARRAY_ITEMS {
        return Err(format!(
            "Argument {at} is an array of {} items; at most {MAX_ARG_ARRAY_ITEMS} are taken.",
            items.len()
        ));
    }
    if items.iter().any(is_handle) {
        return object_array(items, at);
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match scalar(item, at) {
            Some(value) => out.push(value?),
            None => {
                return Err(format!(
                    "Argument {at} is an array holding something other than booleans, numbers \
                     and strings; an array takes only plain values, or only object handles \
                     ({{\"handle\": \"obj-...\"}}). Arrays of arrays and null items are not \
                     taken."
                ));
            }
        }
    }
    Ok(GenericArg::Array(out))
}

/// `{"handle": "obj-..."}`, `{"missing": true}` or `{"out": true}`.
fn object(fields: &serde_json::Map<String, Value>, at: usize) -> Result<GenericArg, String> {
    let only = |key: &str| fields.len() == 1 && fields.contains_key(key);
    if only("handle")
        && let Some(Value::String(text)) = fields.get("handle")
    {
        return HandleText::parse(text.trim()).map(GenericArg::Handle).ok_or_else(|| {
            format!(
                "Argument {at}: \"{}\" is not a handle; give one that se_get or se_call \
                 returned, such as obj-1-1-2-1.",
                safe_text(text, MAX_NAME_CHARS)
            )
        });
    }
    if only("missing") && fields.get("missing") == Some(&Value::Bool(true)) {
        return Ok(GenericArg::Missing);
    }
    if only("out") && fields.get("out") == Some(&Value::Bool(true)) {
        return Ok(GenericArg::Out);
    }
    Err(format!(
        "Argument {at} is an object that is not {{\"handle\": \"obj-...\"}}, \
         {{\"missing\": true}} or {{\"out\": true}}; no other object is taken."
    ))
}

/// One positional argument; `at` is its 1-based position.
fn argument(value: &Value, at: usize) -> Result<GenericArg, String> {
    match value {
        Value::Null => Ok(GenericArg::Null),
        Value::Array(items) => array(items, at),
        Value::Object(fields) => object(fields, at),
        other => match scalar(other, at) {
            Some(value) => value.map(GenericArg::Scalar),
            None => Err(format!("Argument {at} is not a value these tools take.")),
        },
    }
}

/// The positional arguments, at most [`MAX_ARGUMENTS`].
///
/// # Errors
///
/// A sentence naming the first argument that is refused.
pub fn arguments(values: &[Value]) -> Result<Vec<GenericArg>, String> {
    if values.len() > MAX_ARGUMENTS {
        return Err(format!(
            "{} arguments given; at most {MAX_ARGUMENTS} are passed.",
            values.len()
        ));
    }
    values.iter().enumerate().map(|(i, value)| argument(value, i.saturating_add(1))).collect()
}

/// `se_set`'s `value`, of the shapes an argument takes (which of them it writes is checked
/// later, against the property's declared type).
///
/// # Errors
///
/// A sentence naming what is wrong with it.
pub fn value(value: &Value) -> Result<GenericArg, String> {
    argument(value, 1).map_err(|text| match text.strip_prefix("Argument 1") {
        Some(rest) => format!("`value`{rest}"),
        None => text,
    })
}

/// What `se_release` gives back: `handles` (1 to [`MAX_RELEASE_HANDLES`], repeats dropped) or
/// `all: true`, exactly one of them.
///
/// # Errors
///
/// A sentence when neither or both are given, or a handle is not a handle's text.
pub fn release(args: &ReleaseArgs) -> Result<ReleaseRequest, String> {
    let all = args.all == Some(true);
    match (&args.handles, all) {
        (None, true) => Ok(ReleaseRequest::All),
        (Some(_), true) => Err("Give `handles` or `all: true`, not both.".to_owned()),
        (None, false) => {
            Err("Give `handles` (the handles to give back) or `all: true` (every kept handle)."
                .to_owned())
        }
        (Some(texts), false) => handles(texts),
    }
}

fn handles(texts: &[String]) -> Result<ReleaseRequest, String> {
    if texts.is_empty() || texts.len() > MAX_RELEASE_HANDLES {
        return Err(format!(
            "`handles` holds {} handles; give 1 to {MAX_RELEASE_HANDLES}, or `all: true`.",
            texts.len()
        ));
    }
    let mut out: Vec<HandleText> = Vec::with_capacity(texts.len());
    for text in texts {
        let handle = HandleText::parse(text.trim()).ok_or_else(|| {
            format!(
                "\"{}\" in `handles` is not a handle; give ones se_get or se_call returned, \
                 such as obj-1-1-2-1.",
                safe_text(text, MAX_NAME_CHARS)
            )
        })?;
        if !out.contains(&handle) {
            out.push(handle);
        }
    }
    Ok(ReleaseRequest::Handles(out))
}
