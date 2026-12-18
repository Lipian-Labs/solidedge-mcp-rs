// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_set` (issue #91, decision 19 in `docs/plan.md`), which writes one
//! property, with the checks that need no Solid Edge.
//!
//! # Measured on Solid Edge 2026
//!
//! A plain property put works for numbers, strings, booleans, enumerations and objects; a put
//! by reference answers "member not found", so a put is always plain. Solid Edge converts a
//! value of the wrong type instead of refusing it (a string for a number, an integer for a
//! boolean, a number for a string, which left the string empty), so the value is checked
//! against the property's declared type with the strict classes of `se_call`'s arguments
//! ([`classify`]) before anything is sent. A value that is not valid can be taken with no error
//! and no change (an enumeration value that does not exist), so the property is read before and
//! after the put, and the answer says whether the value took ([`took`]).
//!
//! # The check, in order
//!
//! The member's own rules as for the other generic tools ([`signature`]: a signature, not
//! restricted, a property with a `put` accessor, a fixed parameter list), then no parameters
//! (indexed properties are not written in this version), then the declared type and the value
//! ([`check`]). The deny rule ([`policy::check_set`](super::policy::check_set)) follows in the
//! caller, on the name as the index resolved it.

use std::fmt;

use se_index::db::MemberDetail;

use super::refusal::MemberRef;
use super::signature::{self, MAX_ALIAS_DEPTH, NamedKinds, ParamClass, SignatureCall, classify};
use super::{
    CallKind, GenericArg, GenericRefusal, GenericTarget, GenericValue, ObjectType, Scalar,
};

/// Two numbers are the same value when they differ by at most this share of the larger one.
pub const RELATIVE_TOLERANCE: f64 = 1e-9;

/// The type text shown for a property the index declares with no type.
const NO_DECLARED_TYPE: &str = "with no type";

/// The classes of declared types `se_set` writes: plain values and objects, never arrays.
const SETTABLE: [ParamClass; 6] = [
    ParamClass::Text,
    ParamClass::Integer,
    ParamClass::Number,
    ParamClass::Boolean,
    ParamClass::Anything,
    ParamClass::Object,
];

/// A checked `se_set` request.
#[derive(Debug, Clone, PartialEq)]
pub struct SetRequest {
    /// What it writes to.
    pub target: GenericTarget,
    /// The property name, already checked for its form.
    pub member: String,
    /// The value to write.
    pub value: GenericArg,
    /// Check and read only; send no put.
    pub dry_run: bool,
}

/// What the check found out about the property, for the backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetPlan {
    /// Whether it can be read (a `get` or `field` accessor): read before and after the put.
    pub readable: bool,
}

/// The check `se_set` runs on the target's live type identity before anything is read or sent:
/// the index lookup, the value check and the deny rule.
pub type SetCheck<'a> = &'a dyn Fn(&ObjectType) -> Result<SetPlan, GenericRefusal>;

/// A property's value as read before or after the put. An object is never kept: its type is
/// read and its handle given back.
#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    /// A plain value (never [`GenericValue::Object`]).
    Value(GenericValue),
    /// An object, with its live type identity when it offers one.
    Object(Option<ObjectType>),
    /// The property has no `get` accessor.
    NotReadable,
    /// The read failed; the cause in one sentence.
    Failed(String),
}

/// What `se_set` did.
#[derive(Debug, Clone, PartialEq)]
pub struct SetAnswer {
    /// The live type identity of the target.
    pub target_type: ObjectType,
    /// The value before the put.
    pub before: Reading,
    /// The value read after the put; `None` for a dry run (no put was sent).
    pub now: Option<Reading>,
}

/// The outcome of `se_set` that reached the backend: an answer, or a refusal.
#[derive(Debug, Clone, PartialEq)]
pub enum SetOutcome {
    /// Nothing was sent, or Solid Edge refused the put.
    Refused(GenericRefusal),
    /// The put was sent (or, for a dry run, everything was checked and read).
    Done(SetAnswer),
}

/// Why the deny rule refuses a put.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetDenial {
    /// A property of the application object: application settings stay as the user set them.
    Application,
    /// A name never written on any object (`Dirty`, `ReadOnly`, `DisplayAlerts`).
    Name,
}

/// Why `se_set` sends nothing, beyond the refusals it shares with the other generic tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetRefusal {
    /// The property takes parameters (an indexed property).
    TakesParameters(MemberRef),
    /// The value is not one value `se_set` writes: an array, `{"out": true}` or
    /// `{"missing": true}`.
    NotOneValue {
        /// What was given, in words.
        given: &'static str,
    },
    /// The property's declared type is one `se_set` cannot pass.
    UnsupportedType {
        /// The property (boxed to keep the refusal small).
        at: Box<MemberRef>,
        /// The declared type, as the index writes it.
        type_text: String,
    },
    /// The value does not fit the property's declared type.
    ValueType {
        /// The property (boxed to keep the refusal small).
        at: Box<MemberRef>,
        /// The declared type, as the index writes it.
        type_text: String,
        /// What that type takes, in words.
        expected: &'static str,
        /// What was given, in words.
        given: &'static str,
    },
    /// The target is the application itself, refused before its type is read (so the rule does
    /// not rest on the name its type information gives).
    ApplicationTarget {
        /// The property name as given.
        member: String,
    },
    /// The deny rule refuses the property in every mode.
    Denied {
        /// The property, by the name the index resolved.
        at: MemberRef,
        /// Which part of the rule.
        why: SetDenial,
    },
}

impl fmt::Display for SetRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TakesParameters(at) => write!(f, "{at} {TAKES_PARAMETERS}"),
            Self::NotOneValue { given } => write!(f, "{ONE_VALUE} {given} was given. {UNSENT}"),
            Self::UnsupportedType { at, type_text } => {
                write!(f, "{at} is declared {type_text}{UNSUPPORTED_TYPE}")
            }
            Self::ValueType { at, type_text, expected, given } => write!(
                f,
                "{at} is declared {type_text} and takes {expected}; {given} was given. {COERCES}"
            ),
            Self::ApplicationTarget { member } => {
                write!(f, "se_set never writes {member} of the application: {DENIED_APPLICATION}")
            }
            Self::Denied { at, why } => {
                let (member, object) = (&at.member, &at.object);
                let reason = match why {
                    SetDenial::Application => DENIED_APPLICATION,
                    SetDenial::Name => DENIED_NAME,
                };
                write!(f, "se_set never writes {member} of {object}: {reason}")
            }
        }
    }
}

const TAKES_PARAMETERS: &str = "takes parameters (an indexed property), which se_set does not \
                                write in this version; nothing was sent.";
const ONE_VALUE: &str = "se_set writes one value: a boolean, a number, a string, an object \
                         handle ({\"handle\": \"obj-...\"}) or null (no object);";
const UNSENT: &str = "Nothing was sent.";
const UNSUPPORTED_TYPE: &str = ", a type se_set cannot pass; nothing was sent.";
const COERCES: &str = "Nothing was sent: Solid Edge converts a value of another type instead of \
                       refusing it.";
const DENIED_APPLICATION: &str = "the application's settings (alerts, visibility, \
                                  interactivity, screen updating and the rest) stay as the user \
                                  set them, in every mode. Nothing was sent.";
const DENIED_NAME: &str = "Dirty, ReadOnly and DisplayAlerts are never written on any object, \
                           in any mode (se_save and se_close rely on the first two, and alerts \
                           are left to the user). Nothing was sent.";

/// The named types `se_set`'s check needs the kinds of: those of the parameters (refused, but
/// looked at in order) and that of the property's own type.
#[must_use]
pub fn named_types(detail: &MemberDetail) -> Vec<String> {
    let mut names = signature::named_types(detail);
    names.extend(detail.return_type.as_deref().and_then(signature::named_type));
    names.sort_unstable();
    names.dedup();
    names
}

/// A property to check against its index entry, with the value to write.
#[derive(Debug, Clone, Copy)]
pub struct SetCall<'a> {
    /// The property on the target's live type, for the refusals.
    pub at: &'a MemberRef,
    /// The value.
    pub value: &'a GenericArg,
    /// The kinds of the named types the property uses ([`named_types`]).
    pub named: &'a NamedKinds,
}

/// Whether `value` is one value `se_set` writes: a plain value, a handle or null.
#[must_use]
pub fn is_one_value(value: &GenericArg) -> bool {
    matches!(value, GenericArg::Scalar(_) | GenericArg::Handle(_) | GenericArg::Null)
}

/// Checks a put of `call.value` against the property's index entry `detail` (see the module
/// docs), and answers whether the property can be read back.
///
/// # Errors
///
/// The first [`GenericRefusal`] found.
pub fn check(detail: &MemberDetail, call: &SetCall<'_>) -> Result<SetPlan, GenericRefusal> {
    let own = SignatureCall { kind: CallKind::Set, at: call.at, args: &[], named: call.named };
    signature::check_member(detail, &own)?;
    if !detail.params.is_empty() {
        return Err(SetRefusal::TakesParameters(call.at.clone()).into());
    }
    let type_text = detail.return_type.as_deref().unwrap_or(NO_DECLARED_TYPE).to_owned();
    let class = classify(&type_text, call.named, MAX_ALIAS_DEPTH);
    let at = || Box::new(call.at.clone());
    if !SETTABLE.contains(&class) {
        return Err(SetRefusal::UnsupportedType { at: at(), type_text }.into());
    }
    let given = call.value.kind_word();
    if !is_one_value(call.value) {
        return Err(SetRefusal::NotOneValue { given }.into());
    }
    if !class.fits(call.value) {
        let expected = class.expected();
        return Err(SetRefusal::ValueType { at: at(), type_text, expected, given }.into());
    }
    let readable = detail.accessors.iter().any(|a| a == "get" || a == "field");
    Ok(SetPlan { readable })
}

/// Whether `a` and `b` are the same number, within [`RELATIVE_TOLERANCE`]. A number that is
/// not finite is the same as nothing (the tolerance would be infinite).
#[must_use]
pub fn close(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= RELATIVE_TOLERANCE * a.abs().max(b.abs())
}

/// Whether the number read back is the number sent: [`close`], or exactly the sent number as a
/// single-precision property stores it (`0.02` reads back `0.019999999552965164`).
#[allow(clippy::cast_possible_truncation, reason = "the rounding to single precision is the point")]
fn read_back(sent: f64, now: f64) -> bool {
    close(sent, now) || (sent.is_finite() && now.to_bits() == f64::from(sent as f32).to_bits())
}

/// Whether the plain value `now` is the plain value `sent`: the same kind and value; an integer
/// and a number compare as numbers.
fn same(sent: &Scalar, now: &GenericValue) -> bool {
    match (sent, now) {
        (Scalar::Bool(a), GenericValue::Bool(b)) => a == b,
        (Scalar::Text(a), GenericValue::Text(b)) => a == b,
        (Scalar::Int(a), GenericValue::Int(b)) => a == b,
        (Scalar::Int(a), GenericValue::Number(b)) => read_back(*a as f64, *b),
        (Scalar::Number(a), GenericValue::Number(b)) => read_back(*a, *b),
        (Scalar::Number(a), GenericValue::Int(b)) => read_back(*a, *b as f64),
        _ => false,
    }
}

/// Whether the value read after the put shows that `sent` took: `Some(true)` or `Some(false)`,
/// or `None` when nothing can be said (an object was sent and an object reads back, or the
/// property could not be read).
#[must_use]
pub fn took(sent: &GenericArg, now: &Reading) -> Option<bool> {
    match (sent, now) {
        (_, Reading::NotReadable | Reading::Failed(_)) => None,
        (GenericArg::Handle(_), Reading::Object(_)) => None,
        (GenericArg::Null, Reading::Value(GenericValue::Nothing | GenericValue::Empty)) => {
            Some(true)
        }
        (GenericArg::Scalar(value), Reading::Value(read)) => Some(same(value, read)),
        _ => Some(false),
    }
}

impl From<SetRefusal> for GenericRefusal {
    fn from(refusal: SetRefusal) -> Self {
        Self::Set(refusal)
    }
}

#[cfg(test)]
mod tests;
