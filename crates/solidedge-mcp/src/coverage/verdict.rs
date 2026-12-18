// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`verdict`]: what `se_get` and `se_call` do with one member of the API index.
//!
//! The verdict comes from the functions the tools run, not from rules written again here: the
//! member goes through [`signature::check`] as `se_get` (a property, event or constant) or
//! `se_call` (a method) would send it, with one argument per parameter that fits the parameter's
//! class ([`classify`]) or, for an optional one whose type cannot be passed, left out. A member
//! that passes must need no more arguments than the tools pass ([`MAX_ARGUMENTS`]), and a method
//! then goes through [`policy::check`] in `full` mode.
//! So a parameter is refused exactly when the tools cannot pass it, and the first refusal the
//! check finds is the verdict. Only the sub-reason of a parameter type that cannot be passed
//! ([`ParamReason`]) is decided here, and it only sorts refusals the check already made.

use se_com::automation::MAX_ARGUMENTS;
use se_index::db::{MemberDetail, MemberKind, ParamInfo};

use crate::backend::generic::refusal::{FoundKind, MemberRef, Rule};
use crate::backend::generic::signature::{
    self, MAX_ALIAS_DEPTH, NamedKind, NamedKinds, ParamClass, SignatureCall, classify, declared,
};
use crate::backend::generic::{
    CallKind, GenericArg, GenericRefusal, ObjectType, Scalar, byref, policy,
};
use crate::mode::Mode;

/// The base names of dates and exact numbers, which the tools cannot pass.
pub const DATE_LIKE_TYPES: [&str; 3] = ["DATE", "CURRENCY", "DECIMAL"];

/// What the generic tools do with one member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Verdict {
    /// `se_get` reads it: a readable property whose parameters the tool can pass.
    Get,
    /// `se_call` runs it in `full` mode: a method whose parameters the tool can pass.
    Call,
    /// Neither tool reaches it.
    Refused(Refusal),
}

/// Why neither tool reaches a member, in the order the check looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Refusal {
    /// Known only from a help page: no signature to check against.
    HelpOnly,
    /// Marked restricted in the type library.
    Restricted,
    /// An event.
    Event,
    /// A property that can only be written.
    WriteOnly,
    /// Takes a variable number of arguments.
    VariableArguments,
    /// Has an output parameter passed by reference.
    ByReference,
    /// Has a parameter whose type the tools cannot pass.
    Parameter(ParamReason),
    /// Needs more arguments than the tools pass in one call.
    TooManyArguments,
    /// A method the deny rule refuses in every mode.
    Denied,
    /// Any other refusal of the check (a constant, for example); none is expected.
    Other,
}

/// Why a parameter's type cannot be passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ParamReason {
    /// An array of objects the tools cannot pass (one written with more than one pointer).
    ArrayOfObjects,
    /// A record, or a named type the index does not know as one kind.
    NamedType,
    /// A date, currency or decimal.
    DateLike,
    /// Anything else (raw pointers, codes, an object by value, nested arrays).
    Other,
}

/// The access the tools would use for `detail`.
fn call_kind(detail: &MemberDetail) -> CallKind {
    if matches!(detail.kind, MemberKind::Method) { CallKind::Call } else { CallKind::Get }
}

/// An argument that fits a parameter of `class`; for [`ParamClass::Unsupported`] the check
/// refuses the parameter before it looks at the argument.
fn sample(class: ParamClass) -> GenericArg {
    match class {
        ParamClass::Text => GenericArg::Scalar(Scalar::Text(String::new())),
        ParamClass::Integer => GenericArg::Scalar(Scalar::Int(0)),
        ParamClass::Number => GenericArg::Scalar(Scalar::Number(0.0)),
        ParamClass::Boolean => GenericArg::Scalar(Scalar::Bool(false)),
        // An empty array fits an array of objects too.
        ParamClass::Array | ParamClass::ObjectArray => GenericArg::Array(Vec::new()),
        ParamClass::Anything | ParamClass::Object | ParamClass::Unsupported => GenericArg::Null,
    }
}

/// The argument a client would send for `param`: one that fits its class, or a left-out one
/// for an optional parameter whose type cannot be passed (the check accepts a left-out
/// optional argument before it looks at the type).
fn sample_for(param: &ParamInfo, named: &NamedKinds) -> GenericArg {
    let class = classify(param.type_text.as_deref().unwrap_or_default(), named, MAX_ALIAS_DEPTH);
    if param.optional && class == ParamClass::Unsupported {
        return GenericArg::Missing;
    }
    sample(class)
}

/// One argument per parameter of `detail`.
fn sample_args(detail: &MemberDetail, named: &NamedKinds) -> Vec<GenericArg> {
    let is_method = matches!(detail.kind, MemberKind::Method);
    let one = |p: &ParamInfo| {
        if is_method && byref::is_output(p) { GenericArg::Out } else { sample_for(p, named) }
    };
    detail.params.iter().map(one).collect()
}

/// The fewest arguments a call of `detail` passes: up to its last required parameter, as
/// arguments are positional and only trailing optional ones can be left off.
fn fewest_arguments(detail: &MemberDetail) -> usize {
    detail.params.iter().rposition(|p| !p.optional).map_or(0, |last| last.saturating_add(1))
}

/// Why a parameter declared `type_text` cannot be passed, following at most `budget` alias
/// levels.
fn reason_within(type_text: &str, named: &NamedKinds, budget: usize) -> ParamReason {
    let d = declared(type_text);
    if d.array {
        if classify(d.base, named, budget) == ParamClass::Object {
            return ParamReason::ArrayOfObjects;
        }
        return reason_within(d.base, named, budget);
    }
    if DATE_LIKE_TYPES.contains(&d.base) {
        return ParamReason::DateLike;
    }
    match signature::named_type(d.base).map(|name| named.get(&name)) {
        Some(NamedKind::Alias(target)) => match budget.checked_sub(1) {
            Some(left) => reason_within(&target, named, left),
            None => ParamReason::Other,
        },
        Some(NamedKind::Other) => ParamReason::NamedType,
        Some(NamedKind::Enum | NamedKind::Interface) | None => ParamReason::Other,
    }
}

/// Why a parameter declared `type_text`, which [`classify`] refuses, cannot be passed.
#[must_use]
pub fn param_reason(type_text: &str, named: &NamedKinds) -> ParamReason {
    reason_within(type_text, named, MAX_ALIAS_DEPTH)
}

/// The refusal a check answer stands for.
fn refusal(refused: &GenericRefusal, named: &NamedKinds) -> Refusal {
    match refused {
        GenericRefusal::HelpOnly(_) => Refusal::HelpOnly,
        GenericRefusal::Restricted(_) => Refusal::Restricted,
        GenericRefusal::WrongKind { found: FoundKind::Event, .. } => Refusal::Event,
        GenericRefusal::WrongKind { found: FoundKind::WriteOnlyProperty, .. } => Refusal::WriteOnly,
        GenericRefusal::VariableArguments(_) => Refusal::VariableArguments,
        GenericRefusal::ByReference { .. } | GenericRefusal::UnsupportedOutput { .. } => {
            Refusal::ByReference
        }
        GenericRefusal::UnsupportedType { type_text, .. } => {
            Refusal::Parameter(param_reason(type_text, named))
        }
        GenericRefusal::NotAllowed { rule: Rule::DenyList, .. } => Refusal::Denied,
        _ => Refusal::Other,
    }
}

/// What `se_get` and `se_call` do with `detail`; `named` gives the kinds of the named types
/// its parameters use, as the tools look them up.
#[must_use]
pub fn verdict(detail: &MemberDetail, named: &NamedKinds) -> Verdict {
    let kind = call_kind(detail);
    let object = ObjectType { name: detail.type_name.clone(), library: detail.library.clone() };
    let at = MemberRef { object, member: detail.name.clone() };
    let args = sample_args(detail, named);
    let call = SignatureCall { kind, at: &at, args: &args, named };
    if let Err(refused) = signature::check(detail, &call) {
        return Verdict::Refused(refusal(&refused, named));
    }
    if fewest_arguments(detail) > MAX_ARGUMENTS {
        return Verdict::Refused(Refusal::TooManyArguments);
    }
    match (policy::check(Mode::Full, kind, &detail.name), kind) {
        (Ok(()), CallKind::Call) => Verdict::Call,
        // `call_kind` answers a get or a call only.
        (Ok(()), CallKind::Get | CallKind::Set) => Verdict::Get,
        (Err(refused), _) => Verdict::Refused(refusal(&refused, named)),
    }
}

/// Whether `se_call` runs a method named `name` in `mode`, by the permission mode's own check.
#[must_use]
pub fn mode_allows(mode: Mode, name: &str) -> bool {
    policy::check(mode, CallKind::Call, name).is_ok()
}

/// Whether `detail` is a property that can be written: one `se_set` would try
/// ([`super::set::set_verdict`] says what it does with it).
#[must_use]
pub fn is_writable_property(detail: &MemberDetail) -> bool {
    let writes = detail.accessors.iter().any(|a| a == "put" || a == "putref");
    matches!(detail.kind, MemberKind::Property) && writes
}

#[cfg(test)]
mod tests;
