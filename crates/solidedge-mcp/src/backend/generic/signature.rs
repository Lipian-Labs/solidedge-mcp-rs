// SPDX-License-Identifier: MIT OR Apache-2.0
//! The check of a generic call against the member's entry in the API index: pure logic over a
//! [`MemberDetail`] and the parsed arguments, with no COM and no database handle.
//!
//! # What is checked, in order
//!
//! The member must have a signature (not help-only), must not be restricted, must be what the
//! tool needs (`se_get`: a property that can be read, `get` or `field` accessor; `se_call`: a
//! method; `se_set`: a property with a `put` accessor), must not take a variable number of
//! arguments, and for `se_get` must have no by-reference parameter (`out` or `in out`). Then the
//! argument count (at least the required parameters, at most all of them), `{"missing": true}`
//! only for optional parameters, and each argument's type, coarsely ([`classify`]). An `out` or
//! `in out` parameter of `se_call` is checked by [`byref`](super::byref), which also says how to
//! send it; `{"out": true}` for any other parameter is refused.
//!
//! # Inputs written with a pointer, and arrays of objects
//!
//! Measured on Solid Edge 2026 (decision 18 in `docs/plan.md`): an `in` parameter declared with
//! one pointer to a value type (`double*`, `BSTR*`, `VARIANT*`, an enumeration `*`) takes the
//! plain value, so it is classed and sent as the same type without the pointer. An input array
//! of objects (`SAFEARRAY(IDispatch*)`, `SAFEARRAY(Interface*)*`) takes object handles, sent as
//! a typed array of objects; the plan names its position ([`CallPlan::object_arrays`]) so an
//! empty array is sent with that type too. An input array of plain values is sent as a typed
//! array of its declared element type, its items checked first ([`arrays`]).
//!
//! # Declared types
//!
//! The index writes a type as the IDL does: a base name and its pointers (`long`, `BSTR`,
//! `IDispatch*`, `RefPlane*`), or `SAFEARRAY(element)` with its pointers; the type-library
//! reader writes `short`, `long`, `int`, `char`, the `unsigned` kinds, `int64`, `uint64`,
//! `single`, `double`, `BSTR`, `VARIANT_BOOL`, `VARIANT`, `IDispatch*`, `IUnknown*`, `DATE`,
//! `CURRENCY`, `DECIMAL`, `SCODE`, and a named type (enumeration, interface, alias, record) by
//! its name. A named type is told apart by its kind in the index, which the caller looks up
//! ([`NamedKinds`]). Anything this table cannot place is refused as unsupported, never guessed.

use std::collections::BTreeMap;

use se_index::db::{MemberDetail, MemberKind, ParamInfo};

use super::arrays;
use super::byref::{self, CallPlan};
use super::refusal::{FoundKind, GenericRefusal, MemberRef, ParamRef};
use super::{CallKind, GenericArg, Scalar};

/// How many alias levels are followed to reach a type that can be placed.
pub const MAX_ALIAS_DEPTH: usize = 4;

/// The base names of string types.
const TEXT_TYPES: [&str; 1] = ["BSTR"];
/// The base names of integer types.
const INTEGER_TYPES: [&str; 20] = [
    "char",
    "short",
    "long",
    "int",
    "int64",
    "hyper",
    "__int64",
    "unsigned char",
    "unsigned short",
    "unsigned long",
    "unsigned int",
    "uint64",
    "BYTE",
    "SHORT",
    "USHORT",
    "LONG",
    "ULONG",
    "INT",
    "UINT",
    "DWORD",
];
/// The base names of floating-point types.
const NUMBER_TYPES: [&str; 5] = ["single", "float", "double", "FLOAT", "DOUBLE"];
/// The base names of boolean types.
const BOOLEAN_TYPES: [&str; 1] = ["VARIANT_BOOL"];
/// The base name of the type that takes anything.
const VARIANT_TYPE: &str = "VARIANT";
/// The base names of object types, written with one pointer.
const OBJECT_TYPES: [&str; 2] = ["IDispatch", "IUnknown"];
/// The base names the index writes for types that cannot be passed (dates, exact numbers,
/// codes, raw strings, pointers).
const UNSUPPORTED_TYPES: [&str; 9] =
    ["DATE", "CURRENCY", "DECIMAL", "SCODE", "HRESULT", "LPSTR", "LPWSTR", "INT_PTR", "void"];
/// How a `SAFEARRAY` type starts and ends.
const SAFEARRAY_OPEN: &str = "SAFEARRAY(";
const SAFEARRAY_CLOSE: &str = ")";

/// What a named type is, as the index says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedKind {
    /// An enumeration: takes an integer.
    Enum,
    /// An interface, dispinterface or class: a pointer to it takes an object.
    Interface,
    /// An alias of the type written here.
    Alias(String),
    /// Anything else, or not one kind across libraries, or not in the index.
    Other,
}

/// The kinds of the named types a member's parameters use, by name ignoring ASCII case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedKinds(BTreeMap<String, NamedKind>);

impl NamedKinds {
    /// Records the kind of `name`.
    pub fn insert(&mut self, name: &str, kind: NamedKind) {
        self.0.insert(name.to_ascii_lowercase(), kind);
    }

    /// The kind of `name`; [`NamedKind::Other`] when not recorded.
    #[must_use]
    pub fn get(&self, name: &str) -> NamedKind {
        self.0.get(&name.to_ascii_lowercase()).cloned().unwrap_or(NamedKind::Other)
    }
}

/// What a parameter takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamClass {
    /// A string.
    Text,
    /// An integer.
    Integer,
    /// A number or an integer.
    Number,
    /// A boolean.
    Boolean,
    /// Anything (`VARIANT`).
    Anything,
    /// An object handle or null.
    Object,
    /// An array of plain values.
    Array,
    /// An array of object handles, possibly empty.
    ObjectArray,
    /// Nothing these tools can pass.
    Unsupported,
}

impl ParamClass {
    /// What it takes, in words.
    #[must_use]
    pub fn expected(self) -> &'static str {
        match self {
            Self::Text => "a string",
            Self::Integer => "an integer",
            Self::Number => "a number",
            Self::Boolean => "a boolean (true or false)",
            Self::Anything => "any value",
            Self::Object => "an object handle ({\"handle\": \"obj-...\"}) or null",
            Self::Array => "an array",
            Self::ObjectArray => {
                "an array of object handles ([{\"handle\": \"obj-...\"}, ...], empty allowed)"
            }
            Self::Unsupported => "nothing these tools can pass",
        }
    }

    /// Whether `arg` fits; a left-out argument is checked before. An empty array fits an
    /// array of objects too: it holds nothing that says otherwise.
    pub(super) fn fits(self, arg: &GenericArg) -> bool {
        match (self, arg) {
            (Self::ObjectArray, GenericArg::Array(items)) => items.is_empty(),
            _ => matches!(
                (self, arg),
                (Self::Anything, _)
                    | (Self::Text, GenericArg::Scalar(Scalar::Text(_)))
                    | (Self::Integer, GenericArg::Scalar(Scalar::Int(_)))
                    | (Self::Number, GenericArg::Scalar(Scalar::Int(_) | Scalar::Number(_)))
                    | (Self::Boolean, GenericArg::Scalar(Scalar::Bool(_)))
                    | (Self::Object, GenericArg::Handle(_) | GenericArg::Null)
                    | (Self::Array, GenericArg::Array(_))
                    | (Self::ObjectArray, GenericArg::ObjectArray(_))
            ),
        }
    }

    /// Whether it is a plain value: a string, a number, a boolean or anything.
    fn is_plain(self) -> bool {
        matches!(self, Self::Text | Self::Integer | Self::Number | Self::Boolean | Self::Anything)
    }
}

/// A declared type split into its base and its pointer depth.
pub(crate) struct Declared<'a> {
    /// The base name, or for a `SAFEARRAY` its element's type text.
    pub(crate) base: &'a str,
    /// Whether it is a `SAFEARRAY`.
    pub(crate) array: bool,
    /// How many `*` follow.
    pub(super) depth: usize,
}

/// `text` split into its base and its pointer depth.
pub(crate) fn declared(text: &str) -> Declared<'_> {
    let trimmed = text.trim();
    let base = trimmed.trim_end_matches('*').trim_end();
    let depth = trimmed.len().saturating_sub(trimmed.trim_end_matches('*').len());
    match base.strip_prefix(SAFEARRAY_OPEN).and_then(|rest| rest.strip_suffix(SAFEARRAY_CLOSE)) {
        Some(element) => Declared { base: element, array: true, depth },
        None => Declared { base, array: false, depth },
    }
}

/// The class of a built-in value type written without pointers.
fn builtin(name: &str) -> Option<ParamClass> {
    let class = if TEXT_TYPES.contains(&name) {
        ParamClass::Text
    } else if INTEGER_TYPES.contains(&name) {
        ParamClass::Integer
    } else if NUMBER_TYPES.contains(&name) {
        ParamClass::Number
    } else if BOOLEAN_TYPES.contains(&name) {
        ParamClass::Boolean
    } else if name == VARIANT_TYPE {
        ParamClass::Anything
    } else if OBJECT_TYPES.contains(&name) || UNSUPPORTED_TYPES.contains(&name) {
        ParamClass::Unsupported
    } else {
        return None;
    };
    Some(class)
}

/// The class of a `SAFEARRAY` written `d`: plain elements make an array, object elements an
/// array of objects; one pointer at most.
fn array_class(d: &Declared<'_>, named: &NamedKinds, budget: usize) -> ParamClass {
    if d.depth > 1 {
        return ParamClass::Unsupported;
    }
    match written(d.base, named, budget) {
        ParamClass::Object => ParamClass::ObjectArray,
        element if element.is_plain() => ParamClass::Array,
        _ => ParamClass::Unsupported,
    }
}

/// What a type declared `type_text` takes, as written, without the rule for inputs written with
/// a pointer: used for alias targets and array elements, where a pointer to a value is not a
/// value.
fn written(type_text: &str, named: &NamedKinds, budget: usize) -> ParamClass {
    let d = declared(type_text);
    if d.array {
        return array_class(&d, named, budget);
    }
    match (d.depth, builtin(d.base)) {
        (0, Some(class)) => class,
        (1, _) if OBJECT_TYPES.contains(&d.base) => ParamClass::Object,
        (1, None) if named.get(d.base) == NamedKind::Interface => ParamClass::Object,
        (0, None) => match named.get(d.base) {
            NamedKind::Enum => ParamClass::Integer,
            NamedKind::Alias(target) => match budget.checked_sub(1) {
                Some(left) => written(&target, named, left),
                None => ParamClass::Unsupported,
            },
            NamedKind::Interface | NamedKind::Other => ParamClass::Unsupported,
        },
        _ => ParamClass::Unsupported,
    }
}

/// What an input parameter declared `type_text` takes; `named` gives the kinds of named types,
/// and `budget` the alias levels still followed. A type written with one pointer to a plain
/// value type (`double*`, `VARIANT*`, an enumeration `*`) takes that plain value; an array of
/// objects takes object handles.
#[must_use]
pub fn classify(type_text: &str, named: &NamedKinds, budget: usize) -> ParamClass {
    let class = written(type_text, named, budget);
    let d = declared(type_text);
    if class != ParamClass::Unsupported || d.array || d.depth != 1 {
        return class;
    }
    match written(d.base, named, budget) {
        plain if plain.is_plain() => plain,
        _ => ParamClass::Unsupported,
    }
}

/// The named type in `type_text` whose kind [`classify`] needs; `None` for a built-in type.
#[must_use]
pub fn named_type(type_text: &str) -> Option<String> {
    let d = declared(type_text);
    if d.array {
        return named_type(d.base);
    }
    builtin(d.base).is_none().then(|| d.base.to_owned())
}

/// The named types the parameters of `detail` use, for the caller to look up.
#[must_use]
pub fn named_types(detail: &MemberDetail) -> Vec<String> {
    let texts = detail.params.iter().filter_map(|p| p.type_text.as_deref());
    let mut names: Vec<String> = texts.filter_map(named_type).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The entry to check when the index answers several: the first with a signature.
#[must_use]
pub fn pick(found: &[MemberDetail]) -> Option<&MemberDetail> {
    found.iter().find(|d| !d.help_only).or_else(|| found.first())
}

/// A generic call to check against a member's index entry.
#[derive(Debug, Clone, Copy)]
pub struct SignatureCall<'a> {
    /// Get or call.
    pub kind: CallKind,
    /// The member on the target's live type, for the refusals.
    pub at: &'a MemberRef,
    /// The arguments.
    pub args: &'a [GenericArg],
    /// The kinds of the named types the parameters use.
    pub named: &'a NamedKinds,
}

/// What the member is, when it is not what `kind` needs. `se_set` needs a property with a
/// `put` accessor (the index has no `putref` one, and a put by reference is refused), so for it
/// a property without one is a read-only property.
fn wrong_kind(detail: &MemberDetail, kind: CallKind) -> Option<FoundKind> {
    let readable = detail.accessors.iter().any(|a| a == "get" || a == "field");
    let writable = detail.accessors.iter().any(|a| a == "put");
    let found = match detail.kind {
        MemberKind::Method => FoundKind::Method,
        MemberKind::Property if kind == CallKind::Set && !writable => FoundKind::ReadOnlyProperty,
        MemberKind::Property if readable => FoundKind::Property,
        MemberKind::Property => FoundKind::WriteOnlyProperty,
        MemberKind::Event => FoundKind::Event,
        MemberKind::Constant => FoundKind::Constant,
    };
    let fits = matches!(
        (kind, found),
        (CallKind::Get, FoundKind::Property)
            | (CallKind::Call, FoundKind::Method)
            | (CallKind::Set, FoundKind::Property | FoundKind::WriteOnlyProperty)
    );
    (!fits).then_some(found)
}

/// The parameter at `position`, for a refusal.
pub(super) fn param_ref(position: usize, param: &ParamInfo) -> ParamRef {
    ParamRef { position, name: param.name.clone() }
}

/// The member's own rules: a signature, not restricted, the right kind, a fixed parameter list,
/// and for a get no output parameter. `se_set` runs them too ([`super::set::check`]).
pub(super) fn check_member(
    detail: &MemberDetail,
    call: &SignatureCall<'_>,
) -> Result<(), GenericRefusal> {
    let at = || call.at.clone();
    if detail.help_only {
        return Err(GenericRefusal::HelpOnly(at()));
    }
    if detail.restricted {
        return Err(GenericRefusal::Restricted(at()));
    }
    if let Some(found) = wrong_kind(detail, call.kind) {
        return Err(GenericRefusal::WrongKind { at: at(), kind: call.kind, found });
    }
    if detail.vararg {
        return Err(GenericRefusal::VariableArguments(at()));
    }
    let output = detail.params.iter().enumerate().find(|(_, p)| byref::is_output(p));
    if let Some((position, param)) = output
        && call.kind == CallKind::Get
    {
        return Err(GenericRefusal::ByReference { at: at(), param: param_ref(position, param) });
    }
    Ok(())
}

/// The argument count against the parameters.
fn check_count(detail: &MemberDetail, call: &SignatureCall<'_>) -> Result<(), GenericRefusal> {
    let given = call.args.len();
    let required = detail.params.iter().filter(|p| !p.optional).count();
    if given < required {
        return Err(GenericRefusal::TooFewArguments { at: call.at.clone(), required, given });
    }
    let most = detail.params.len();
    if given > most {
        return Err(GenericRefusal::TooManyArguments { at: call.at.clone(), most, given });
    }
    Ok(())
}

/// One argument against its parameter: the parameter's class, `None` when the argument is left
/// out.
fn check_argument(
    call: &SignatureCall<'_>,
    param: (usize, &ParamInfo),
    arg: &GenericArg,
) -> Result<Option<ParamClass>, GenericRefusal> {
    let (position, info) = param;
    let at = call.at.clone();
    if matches!(arg, GenericArg::Out) {
        return Err(GenericRefusal::NotAnOutput {
            at: Box::new(at),
            param: param_ref(position, info),
        });
    }
    if matches!(arg, GenericArg::Missing) {
        if info.optional {
            return Ok(None);
        }
        return Err(GenericRefusal::MissingRequired { at, param: param_ref(position, info) });
    }
    let type_text = info.type_text.clone().unwrap_or_default();
    let class = classify(&type_text, call.named, MAX_ALIAS_DEPTH);
    if class == ParamClass::Unsupported {
        return Err(GenericRefusal::UnsupportedType {
            at: Box::new(at),
            param: param_ref(position, info),
            type_text,
        });
    }
    if class.fits(arg) {
        return Ok(Some(class));
    }
    Err(GenericRefusal::ArgumentType {
        at: Box::new(at),
        param: param_ref(position, info),
        type_text,
        expected: class.expected(),
        given: arg.kind_word(),
    })
}

/// Checks a generic call against the member's index entry `detail` (see the module docs), and
/// answers how to send its by-reference parameters and its input arrays of objects.
///
/// # Errors
///
/// The first [`GenericRefusal`] found.
pub fn check(detail: &MemberDetail, call: &SignatureCall<'_>) -> Result<CallPlan, GenericRefusal> {
    check_member(detail, call)?;
    check_count(detail, call)?;
    let mut plan = CallPlan::default();
    for (position, (info, arg)) in detail.params.iter().zip(call.args).enumerate() {
        if byref::is_output(info) {
            plan.outputs.extend(byref::check_output(call, (position, info), arg)?);
        } else {
            match check_argument(call, (position, info), arg)? {
                Some(ParamClass::ObjectArray) => plan.object_arrays.push(position),
                Some(ParamClass::Array) => {
                    plan.typed_arrays.extend(arrays::check_items(call, (position, info), arg)?);
                }
                _ => {}
            }
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests;
