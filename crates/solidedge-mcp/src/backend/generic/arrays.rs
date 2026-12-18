// SPDX-License-Identifier: MIT OR Apache-2.0
//! Input arrays of plain values (decision 18 in `docs/plan.md`).
//!
//! Measured on Solid Edge 2026: an input declared `SAFEARRAY(double)` or `SAFEARRAY(double)*`,
//! or an array of an enumeration, refuses an array of `VARIANT`s (a type mismatch on that
//! argument) and takes only a typed array of exactly its element type, plain or by reference; a
//! typed array of another element type is refused too. So the element type is read from the
//! declared type by the by-reference table ([`byref`](super::byref), not a second table), each
//! item is checked against it before anything is sent, and the plan names the array
//! ([`InputArray`]) so it is sent typed. An array of `VARIANT`s, and an element type that table
//! cannot place, keep the array of `VARIANT`s.

use se_com::automation::ByRefElement;
use se_index::db::ParamInfo;

use super::byref::{array_element, scalar_fits};
use super::refusal::GenericRefusal;
use super::signature::{
    MAX_ALIAS_DEPTH, NamedKind, NamedKinds, SignatureCall, declared, param_ref,
};
use super::{GenericArg, Scalar};

/// An input array of plain values, sent as a typed array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputArray {
    /// Its 0-based position.
    pub position: usize,
    /// The element type it is sent with.
    pub element: ByRefElement,
}

/// The text inside `SAFEARRAY(...)` of an array type declared `type_text`, aliases followed as
/// [`classify`](super::signature::classify) follows them.
fn element_text(type_text: &str, named: &NamedKinds) -> Option<String> {
    let mut text = type_text.to_owned();
    for _ in 0..=MAX_ALIAS_DEPTH {
        let d = declared(&text);
        if d.array {
            return Some(d.base.to_owned());
        }
        let NamedKind::Alias(target) = named.get(d.base) else {
            return None;
        };
        text = target;
    }
    None
}

/// What an array of `element` takes, in words.
fn expected(element: ByRefElement) -> &'static str {
    match element {
        ByRefElement::F64 | ByRefElement::F32 => "an array of numbers",
        ByRefElement::Bool => "an array of booleans (true or false)",
        ByRefElement::Str => "an array of strings",
        ByRefElement::Object => "an array of object handles",
        ByRefElement::Variant => "an array of plain values",
        ByRefElement::I32 | ByRefElement::U32 | ByRefElement::I16 | ByRefElement::U8 => {
            "an array of integers in the range of its type"
        }
    }
}

/// An item that does not fit `element`, in words.
fn given(element: ByRefElement, item: &Scalar) -> &'static str {
    let integers = matches!(
        element,
        ByRefElement::I32 | ByRefElement::U32 | ByRefElement::I16 | ByRefElement::U8
    );
    match item {
        Scalar::Bool(_) => "an array holding a boolean",
        Scalar::Int(_) if integers => "an array holding an integer out of range",
        Scalar::Int(_) => "an array holding an integer",
        Scalar::Number(_) => "an array holding a number",
        Scalar::Text(_) => "an array holding a string",
    }
}

/// Checks the items of the argument of an input array parameter against its declared element
/// type: the typed array to send, or `None` when it is sent as an array of `VARIANT`s (an array
/// of `VARIANT`, or an element type the table cannot place).
///
/// # Errors
///
/// An item that does not fit the element type, as [`GenericRefusal::ArgumentType`].
pub fn check_items(
    call: &SignatureCall<'_>,
    param: (usize, &ParamInfo),
    arg: &GenericArg,
) -> Result<Option<InputArray>, GenericRefusal> {
    let (position, info) = param;
    let GenericArg::Array(items) = arg else {
        return Ok(None);
    };
    let type_text = info.type_text.clone().unwrap_or_default();
    let element = element_text(&type_text, call.named).and_then(|t| array_element(&t, call.named));
    let Some(element) = element.filter(|e| *e != ByRefElement::Variant) else {
        return Ok(None);
    };
    match items.iter().find(|item| !scalar_fits(element, item)) {
        None => Ok(Some(InputArray { position, element })),
        Some(item) => Err(GenericRefusal::ArgumentType {
            at: Box::new(call.at.clone()),
            param: param_ref(position, info),
            type_text,
            expected: expected(element),
            given: given(element, item),
        }),
    }
}
