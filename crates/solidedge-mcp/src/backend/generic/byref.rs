// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `out` and `in out` parameters of `se_call` (decision 17 in `docs/plan.md`): which type
//! each must be sent as, by reference, from its declared type in the index, and the check of
//! its argument.
//!
//! # Declared types
//!
//! A by-reference parameter is declared with one pointer more than its value type. Measured on
//! Solid Edge 2026, each must be sent as exactly this type, and nothing else works:
//!
//! | Declared | Sent as |
//! |---|---|
//! | `double*` | `VT_BYREF \| VT_R8` |
//! | `single*`, `float*` | `VT_BYREF \| VT_R4` |
//! | `long*`, `int*`, a pointer to an enumeration | `VT_BYREF \| VT_I4` |
//! | `unsigned long*` | `VT_BYREF \| VT_UI4` |
//! | `short*` (by the same rule) | `VT_BYREF \| VT_I2` |
//! | `unsigned char*` (by the same rule) | `VT_BYREF \| VT_UI1` |
//! | `VARIANT_BOOL*`, `BSTR*` | `VT_BYREF \| VT_BOOL`, `VT_BYREF \| VT_BSTR` |
//! | `IDispatch**`, a named interface `**` | `VT_BYREF \| VT_DISPATCH` |
//! | `VARIANT*` | `VT_BYREF \| VT_VARIANT` |
//! | `SAFEARRAY(element)*` of the element types above | `VT_BYREF \| VT_ARRAY \| <element>` |
//!
//! Aliases are followed as for the other parameters. A `double*` output sent as a plain value
//! succeeds and returns nothing, so a type this table cannot place (records, `DATE*`,
//! `CURRENCY*`, `IUnknown**`, the other integer kinds, more pointers) is refused before
//! anything is sent, never guessed.
//!
//! # Arguments
//!
//! An `out` parameter takes `{"out": true}`, or `{"missing": true}` when it is optional (then
//! nothing comes back for it). An `in out` parameter also takes a start value of its type: a
//! number, an integer in its range, a boolean, a string, an object handle or null, any value for
//! a `VARIANT`, an array of such plain values for an array, and an array of object handles for an
//! array of objects (or of `VARIANT`s).

use se_com::automation::{ByRefElement, ByRefKind};
use se_index::db::{Direction, ParamInfo};

use super::arrays::InputArray;
use super::refusal::GenericRefusal;
use super::signature::{
    MAX_ALIAS_DEPTH, NamedKind, NamedKinds, SignatureCall, declared, param_ref,
};
use super::{GenericArg, Scalar};

/// The base name of the object type a by-reference object is declared with (`IDispatch**`).
const DISPATCH: &str = "IDispatch";
/// The pointer depth of a by-reference value (`double*`).
const VALUE_DEPTH: usize = 1;
/// The pointer depth of a by-reference object (`IDispatch**`).
const OBJECT_DEPTH: usize = 2;

/// One `out` or `in out` parameter of a checked call that has an argument, sent by reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputParam {
    /// Its 0-based position.
    pub position: usize,
    /// Its name from the index; empty when the type library gives none.
    pub name: String,
    /// The type it is sent as.
    pub kind: ByRefKind,
}

/// How to send a checked call: its by-reference parameters and its input arrays of objects
/// and of plain values. The default has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallPlan {
    /// The `out` and `in out` parameters given an argument other than `{"missing": true}`, in
    /// parameter order.
    pub outputs: Vec<OutputParam>,
    /// The 0-based positions of the input arrays of objects given an array, in parameter order:
    /// sent as a typed array of objects, an empty one included.
    pub object_arrays: Vec<usize>,
    /// The input arrays of plain values sent as typed arrays, in parameter order.
    pub typed_arrays: Vec<InputArray>,
}

impl CallPlan {
    /// The by-reference parameter at `position`, when there is one.
    #[must_use]
    pub fn output_at(&self, position: usize) -> Option<&OutputParam> {
        self.outputs.iter().find(|output| output.position == position)
    }
}

/// Whether `param` is passed by reference (`out` or `in out`).
#[must_use]
pub fn is_output(param: &ParamInfo) -> bool {
    matches!(param.direction, Some(Direction::Out | Direction::InOut))
}

/// The element a built-in value type is sent as, by reference.
fn builtin_element(name: &str) -> Option<ByRefElement> {
    Some(match name {
        "double" | "DOUBLE" => ByRefElement::F64,
        "single" | "float" | "FLOAT" => ByRefElement::F32,
        "long" | "int" | "LONG" | "INT" => ByRefElement::I32,
        "unsigned long" | "ULONG" | "DWORD" => ByRefElement::U32,
        "short" | "SHORT" => ByRefElement::I16,
        "unsigned char" | "BYTE" => ByRefElement::U8,
        "VARIANT_BOOL" => ByRefElement::Bool,
        "BSTR" => ByRefElement::Str,
        "VARIANT" => ByRefElement::Variant,
        _ => return None,
    })
}

/// The element of a type `base` with `depth` pointers, as a by-reference parameter: a value
/// type with one, an object with two. `budget` is the alias levels still followed.
fn element_of(
    base: &str,
    depth: usize,
    (named, budget): (&NamedKinds, usize),
) -> Option<ByRefElement> {
    if depth == VALUE_DEPTH
        && let Some(element) = builtin_element(base)
    {
        return Some(element);
    }
    if depth == OBJECT_DEPTH && base == DISPATCH {
        return Some(ByRefElement::Object);
    }
    match named.get(base) {
        NamedKind::Enum if depth == VALUE_DEPTH => Some(ByRefElement::I32),
        NamedKind::Interface if depth == OBJECT_DEPTH => Some(ByRefElement::Object),
        NamedKind::Alias(target) => {
            let left = budget.checked_sub(1)?;
            let text = format!("{target}{}", "*".repeat(depth));
            let d = declared(&text);
            if d.array {
                return None;
            }
            element_of(d.base, d.depth, (named, left))
        }
        _ => None,
    }
}

/// What a by-reference parameter declared `type_text` is sent as; `None` when the table in the
/// module docs cannot place it.
#[must_use]
pub fn by_ref_kind(type_text: &str, named: &NamedKinds) -> Option<ByRefKind> {
    let d = declared(type_text);
    if !d.array {
        let element = element_of(d.base, d.depth, (named, MAX_ALIAS_DEPTH))?;
        return Some(ByRefKind { element, array: false });
    }
    if d.depth != VALUE_DEPTH {
        return None;
    }
    let element = array_element(d.base, named)?;
    Some(ByRefKind { element, array: true })
}

/// The element type of an array whose element is declared `element_text` (the text inside
/// `SAFEARRAY(...)`), by the table in the module docs: an element is placed as if it were the
/// by-reference value of its own type. `None` when the table cannot place it.
pub(super) fn array_element(element_text: &str, named: &NamedKinds) -> Option<ByRefElement> {
    let inner = declared(element_text);
    if inner.array {
        return None;
    }
    let depth = inner.depth.saturating_add(VALUE_DEPTH);
    element_of(inner.base, depth, (named, MAX_ALIAS_DEPTH))
}

/// Whether a plain value fits an element.
pub(super) fn scalar_fits(element: ByRefElement, value: &Scalar) -> bool {
    match (element, value) {
        (ByRefElement::Variant, _)
        | (ByRefElement::F64 | ByRefElement::F32, Scalar::Int(_) | Scalar::Number(_))
        | (ByRefElement::Bool, Scalar::Bool(_))
        | (ByRefElement::Str, Scalar::Text(_)) => true,
        (ByRefElement::I32, Scalar::Int(n)) => i32::try_from(*n).is_ok(),
        (ByRefElement::U32, Scalar::Int(n)) => u32::try_from(*n).is_ok(),
        (ByRefElement::I16, Scalar::Int(n)) => i16::try_from(*n).is_ok(),
        (ByRefElement::U8, Scalar::Int(n)) => u8::try_from(*n).is_ok(),
        _ => false,
    }
}

/// Whether `arg` is a start value of `kind` (or `{"out": true}`).
fn start_fits(kind: ByRefKind, arg: &GenericArg) -> bool {
    match arg {
        GenericArg::Out => true,
        GenericArg::Array(items) if kind.array => {
            items.iter().all(|item| scalar_fits(kind.element, item))
        }
        GenericArg::ObjectArray(_) if kind.array => {
            matches!(kind.element, ByRefElement::Object | ByRefElement::Variant)
        }
        _ if kind.array => false,
        GenericArg::Scalar(value) => scalar_fits(kind.element, value),
        GenericArg::Handle(_) | GenericArg::Null => {
            matches!(kind.element, ByRefElement::Object | ByRefElement::Variant)
        }
        GenericArg::Array(_) | GenericArg::ObjectArray(_) => kind.element == ByRefElement::Variant,
        GenericArg::Missing => false,
    }
}

/// What a start value of `kind` is, in words.
fn start_expected(kind: ByRefKind) -> &'static str {
    match (kind.array, kind.element) {
        (false, ByRefElement::F64 | ByRefElement::F32) => "{\"out\": true} or a number",
        (false, ByRefElement::Bool) => "{\"out\": true} or a boolean (true or false)",
        (false, ByRefElement::Str) => "{\"out\": true} or a string",
        (false, ByRefElement::Object) => {
            "{\"out\": true}, an object handle ({\"handle\": \"obj-...\"}) or null"
        }
        (false, ByRefElement::Variant) => "{\"out\": true} or any value",
        (false, _) => "{\"out\": true} or an integer in the range of its type",
        (true, ByRefElement::F64 | ByRefElement::F32) => "{\"out\": true} or an array of numbers",
        (true, ByRefElement::Bool) => "{\"out\": true} or an array of booleans",
        (true, ByRefElement::Str) => "{\"out\": true} or an array of strings",
        (true, ByRefElement::Object) => {
            "{\"out\": true} or an array of object handles ([{\"handle\": \"obj-...\"}, ...])"
        }
        (true, ByRefElement::Variant) => "{\"out\": true} or an array of plain values",
        (true, _) => "{\"out\": true} or an array of integers in the range of its type",
    }
}

/// Checks the argument of an `out` or `in out` parameter: the output to send, `None` when an
/// optional one is left out.
///
/// # Errors
///
/// A required parameter left out, a declared type that cannot be passed by reference, a value
/// for an `out` parameter, or a start value of another type.
pub fn check_output(
    call: &SignatureCall<'_>,
    param: (usize, &ParamInfo),
    arg: &GenericArg,
) -> Result<Option<OutputParam>, GenericRefusal> {
    let (position, info) = param;
    let which = || param_ref(position, info);
    let at = || Box::new(call.at.clone());
    if matches!(arg, GenericArg::Missing) {
        if info.optional {
            return Ok(None);
        }
        return Err(GenericRefusal::MissingRequired { at: call.at.clone(), param: which() });
    }
    let type_text = info.type_text.clone().unwrap_or_default();
    let Some(kind) = by_ref_kind(&type_text, call.named) else {
        return Err(GenericRefusal::UnsupportedOutput { at: at(), param: which(), type_text });
    };
    let takes_start = matches!(info.direction, Some(Direction::InOut));
    if !takes_start && !matches!(arg, GenericArg::Out) {
        return Err(GenericRefusal::OutputNeeded { at: at(), param: which() });
    }
    if !start_fits(kind, arg) {
        return Err(GenericRefusal::ArgumentType {
            at: at(),
            param: which(),
            type_text,
            expected: start_expected(kind),
            given: arg.kind_word(),
        });
    }
    Ok(Some(OutputParam { position, name: info.name.clone(), kind }))
}

#[cfg(test)]
mod tests;
