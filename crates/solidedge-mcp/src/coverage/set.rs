// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`set_verdict`]: what `se_set` does with one property that can be written, by the checks the
//! tool runs ([`set::check`] with a value that fits the property's declared type, then
//! [`policy::check_set`] on the member's own type), and [`SetCounts`], their counts.

use std::collections::BTreeMap;

use se_index::db::MemberDetail;

use super::verdict::is_writable_property;
use crate::backend::generic::refusal::MemberRef;
use crate::backend::generic::set::{self, SetCall};
use crate::backend::generic::signature::{MAX_ALIAS_DEPTH, NamedKinds, ParamClass, classify};
use crate::backend::generic::{
    GenericArg, GenericRefusal, ObjectType, Scalar, SetDenial, SetRefusal, policy,
};

/// What `se_set` does with a property that can be written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SetVerdict {
    /// It writes it (in `full` mode).
    Writes,
    /// It refuses it.
    Refused(SetReason),
}

/// Why `se_set` refuses a property that can be written, in the order the tool looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SetReason {
    /// It takes parameters (an indexed property).
    Parameters,
    /// Its declared type is one the tool cannot pass.
    Type,
    /// A property of the application object.
    Application,
    /// A name the deny rule refuses on every object.
    DeniedName,
    /// Any other refusal (help-only, restricted, variable arguments); none is expected.
    Other,
}

/// A value that fits a property of `class`; for a class `se_set` does not write, the check
/// refuses the type before it looks at the value.
fn fitting(class: ParamClass) -> GenericArg {
    match class {
        ParamClass::Text => GenericArg::Scalar(Scalar::Text(String::new())),
        ParamClass::Integer => GenericArg::Scalar(Scalar::Int(0)),
        ParamClass::Number => GenericArg::Scalar(Scalar::Number(0.0)),
        ParamClass::Boolean => GenericArg::Scalar(Scalar::Bool(false)),
        ParamClass::Anything
        | ParamClass::Object
        | ParamClass::Array
        | ParamClass::ObjectArray
        | ParamClass::Unsupported => GenericArg::Null,
    }
}

/// The reason a refusal of the check stands for.
fn reason(refused: &GenericRefusal) -> SetReason {
    match refused {
        GenericRefusal::Set(SetRefusal::TakesParameters(_)) => SetReason::Parameters,
        GenericRefusal::Set(SetRefusal::UnsupportedType { .. }) => SetReason::Type,
        GenericRefusal::Set(SetRefusal::Denied { why: SetDenial::Application, .. }) => {
            SetReason::Application
        }
        GenericRefusal::Set(SetRefusal::Denied { why: SetDenial::Name, .. }) => {
            SetReason::DeniedName
        }
        _ => SetReason::Other,
    }
}

/// What `se_set` does with `detail`, a member of its type taken as the target's live type;
/// `None` when it is not a property that can be written. `named` gives the kinds of the named
/// types it uses ([`set::named_types`]).
#[must_use]
pub fn set_verdict(detail: &MemberDetail, named: &NamedKinds) -> Option<SetVerdict> {
    if !is_writable_property(detail) {
        return None;
    }
    let object = ObjectType { name: detail.type_name.clone(), library: detail.library.clone() };
    let at = MemberRef { object: object.clone(), member: detail.name.clone() };
    let type_text = detail.return_type.as_deref().unwrap_or_default();
    let value = fitting(classify(type_text, named, MAX_ALIAS_DEPTH));
    let checked = set::check(detail, &SetCall { at: &at, value: &value, named })
        .and_then(|_| policy::check_set(&object, &detail.name));
    Some(match checked {
        Ok(()) => SetVerdict::Writes,
        Err(refused) => SetVerdict::Refused(reason(&refused)),
    })
}

/// How many writable properties got each `se_set` verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetCounts(BTreeMap<SetVerdict, u64>);

impl SetCounts {
    /// Counts one property with `verdict`.
    pub fn add(&mut self, verdict: SetVerdict) {
        let slot = self.0.entry(verdict).or_insert(0);
        *slot = slot.saturating_add(1);
    }

    /// How many properties got `verdict`.
    #[must_use]
    pub fn get(&self, verdict: SetVerdict) -> u64 {
        self.0.get(&verdict).copied().unwrap_or(0)
    }

    /// How many properties were counted.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.0.values().fold(0, |sum, n| sum.saturating_add(*n))
    }
}

#[cfg(test)]
mod tests;
