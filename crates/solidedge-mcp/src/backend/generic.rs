// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of the generic tools `se_get`, `se_call` and `se_release` (issue #37), and
//! `se_set` ([`set`], issue #91), with the checks that need no Solid Edge.
//!
//! # The flow
//!
//! A request names a target (the application, the active document, or an object handle a
//! generic call kept), a member and positional arguments ([`GenericRequest`]). The backend
//! resolves the target, reads its live type identity (type name **and** library, an
//! [`ObjectType`]), and hands it to the caller's check, which looks the member up in the API
//! index ([`signature`]) and applies the permission mode ([`policy`]). Only when the check
//! passes is anything sent. Every refusal is a [`GenericRefusal`] with a sentence of its own.
//!
//! # By-reference outputs
//!
//! A method's `out` and `in out` parameters are passed by reference (decision 17 in
//! `docs/plan.md`): the client gives `{"out": true}` ([`GenericArg::Out`]) or, for `in out`, a
//! start value; the check answers which type each must be sent as ([`byref::CallPlan`], from
//! the declared type, never guessed), and the answer carries each output by its parameter's
//! name ([`GenericOutput`]).
//!
//! # Inputs
//!
//! An input written with one pointer to a value type takes the plain value, and an input array
//! of objects takes object handles ([`GenericArg::ObjectArray`]), sent as a typed array of
//! objects; an input array of plain values goes as a typed array of its declared element type
//! (decision 18 in `docs/plan.md`, [`signature`], [`arrays`]).
//!
//! # Kept handles
//!
//! An object a generic call returns is kept past the call, so the client can pass it as a
//! target or an argument later: at most [`MAX_KEPT_HANDLES`] of them, given back with
//! `se_release`. They are the one other exception (with the modeling registry) to the rule
//! that every handle is released before a call returns. Only handles kept this way are
//! accepted by the generic tools; any other handle text is refused as unknown, so a client
//! cannot reach objects other tools hold. A handle is plain text here ([`HandleText`]): the
//! backend maps it to its own handle. `se_items` ([`items`]) keeps the items it lists in the
//! same place, under the same cap, but only when asked.

use std::fmt;

pub mod arrays;
pub mod byref;
pub mod items;
pub mod policy;
pub mod refusal;
pub mod set;
pub mod signature;

pub use arrays::InputArray;
pub use byref::{CallPlan, OutputParam};
pub use refusal::{GenericRefusal, HandlePlace, LiveReason};
pub use set::{
    Reading, SetAnswer, SetCheck, SetDenial, SetOutcome, SetPlan, SetRefusal, SetRequest,
};

/// The most object handles the generic tools keep at once.
pub const MAX_KEPT_HANDLES: usize = 64;
/// The most handles one `se_release` call names.
pub const MAX_RELEASE_HANDLES: usize = 64;
/// The longest string argument taken, in characters.
pub const MAX_ARG_TEXT_CHARS: usize = 4096;
/// The most items an array argument holds.
pub const MAX_ARG_ARRAY_ITEMS: usize = 1024;
/// The longest handle text taken, in bytes: `obj-` and four 10-digit numbers with dashes.
pub const MAX_HANDLE_TEXT_BYTES: usize = 47;
/// The prefix of a handle's text.
const HANDLE_PREFIX: &str = "obj-";
/// The numbers after the prefix: session, epoch, slot and generation.
const HANDLE_PARTS: usize = 4;

/// The text of an object handle, `obj-<session>-<epoch>-<slot>-<generation>`, checked for its
/// form only (each number fits 32 bits). Whether a generic call kept it is the backend's
/// business.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HandleText(String);

impl HandleText {
    /// The handle `text` names, or `None` when it does not have the form.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_HANDLE_TEXT_BYTES {
            return None;
        }
        let rest = text.strip_prefix(HANDLE_PREFIX)?;
        let parts: Vec<&str> = rest.split('-').collect();
        let numbers = parts.iter().all(|p| {
            !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok()
        });
        (parts.len() == HANDLE_PARTS && numbers).then(|| Self(text.to_owned()))
    }

    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HandleText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a generic call addresses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenericTarget {
    /// The application object.
    Application,
    /// The active document.
    ActiveDocument,
    /// An object a generic call kept.
    Handle(HandleText),
}

impl fmt::Display for GenericTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Application => f.write_str("the application"),
            Self::ActiveDocument => f.write_str("the active document"),
            Self::Handle(handle) => write!(f, "object {handle}"),
        }
    }
}

/// A plain value: an argument on its own or an item of an array argument.
#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A number with a fraction (or one too large for an integer).
    Number(f64),
    /// A string, at most [`MAX_ARG_TEXT_CHARS`] characters.
    Text(String),
}

/// One positional argument of a generic call.
#[derive(Debug, Clone, PartialEq)]
pub enum GenericArg {
    /// A plain value.
    Scalar(Scalar),
    /// An object a generic call kept.
    Handle(HandleText),
    /// An optional argument left out.
    Missing,
    /// A null object reference.
    Null,
    /// A one-dimensional array of plain values, at most [`MAX_ARG_ARRAY_ITEMS`].
    Array(Vec<Scalar>),
    /// A one-dimensional array of objects generic calls kept, 1 to [`MAX_ARG_ARRAY_ITEMS`] (an
    /// empty JSON array is an [`Array`](Self::Array)).
    ObjectArray(Vec<HandleText>),
    /// `{"out": true}`: an `out` or `in out` parameter whose value comes back in the answer.
    Out,
}

impl GenericArg {
    /// What it is, for a refusal: "a string", "an object handle", ...
    #[must_use]
    pub fn kind_word(&self) -> &'static str {
        match self {
            Self::Scalar(Scalar::Bool(_)) => "a boolean",
            Self::Scalar(Scalar::Int(_)) => "an integer",
            Self::Scalar(Scalar::Number(_)) => "a number",
            Self::Scalar(Scalar::Text(_)) => "a string",
            Self::Handle(_) => "an object handle",
            Self::Missing => "a left-out argument",
            Self::Null => "null",
            Self::Array(_) => "an array",
            Self::ObjectArray(_) => "an array of object handles",
            Self::Out => "{\"out\": true}",
        }
    }
}

/// Which access a generic call uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// A property get (`se_get`).
    Get,
    /// A method call (`se_call`).
    Call,
    /// A property put (`se_set`).
    Set,
}

impl CallKind {
    /// The tool that makes it.
    #[must_use]
    pub fn tool(self) -> &'static str {
        match self {
            Self::Get => "se_get",
            Self::Call => "se_call",
            Self::Set => "se_set",
        }
    }
}

/// A checked `se_get` or `se_call` request.
#[derive(Debug, Clone, PartialEq)]
pub struct GenericRequest {
    /// Get or call.
    pub kind: CallKind,
    /// What it addresses.
    pub target: GenericTarget,
    /// The member name, already checked for its form.
    pub member: String,
    /// The positional arguments.
    pub args: Vec<GenericArg>,
}

/// An object's live type identity: its type name and the name of the type library that holds
/// the type, as its type information reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectType {
    /// The type name, for example `Application`.
    pub name: String,
    /// The library name, for example `SolidEdgeFramework`.
    pub library: String,
}

impl fmt::Display for ObjectType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (library {})", self.name, self.library)
    }
}

/// An object a generic call returned and kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptObject {
    /// Its handle, to pass as a target or an argument later.
    pub handle: HandleText,
    /// Its live type identity; `None` when it offers no type information.
    pub object_type: Option<ObjectType>,
}

/// A value a generic call returned.
#[derive(Debug, Clone, PartialEq)]
pub enum GenericValue {
    /// No value (a method with no result, `VT_EMPTY`).
    Empty,
    /// The database-style null.
    Null,
    /// A null object reference.
    Nothing,
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A floating-point number.
    Number(f64),
    /// Text.
    Text(String),
    /// A date as an OLE Automation date (days since 1899-12-30, the fraction the time of day).
    Date(f64),
    /// A currency amount, exact, as text.
    Currency(String),
    /// A decimal, exact, as text.
    Decimal(String),
    /// An error code returned as the value.
    ErrorCode(i32),
    /// An object, kept.
    Object(KeptObject),
    /// A one-dimensional array.
    Array(Vec<GenericValue>),
}

/// One by-reference output of a generic call, as Solid Edge left it.
#[derive(Debug, Clone, PartialEq)]
pub struct GenericOutput {
    /// The parameter's 0-based position.
    pub position: usize,
    /// The parameter's name from the index; empty when the type library gives none.
    pub name: String,
    /// Its value.
    pub value: GenericValue,
}

/// What a generic call answered.
#[derive(Debug, Clone, PartialEq)]
pub struct GenericAnswer {
    /// The live type identity of the target.
    pub target_type: ObjectType,
    /// The value.
    pub value: GenericValue,
    /// The by-reference outputs, in parameter order (none for most members).
    pub outputs: Vec<GenericOutput>,
    /// How many handles the generic tools keep now, this answer's and outputs' included.
    pub kept: usize,
}

/// The outcome of a generic call that reached the backend: an answer, or a refusal.
#[derive(Debug, Clone, PartialEq)]
pub enum GenericOutcome {
    /// Nothing was sent, or Solid Edge refused the member or its arguments.
    Refused(GenericRefusal),
    /// The member answered.
    Answered(GenericAnswer),
}

/// Which handles `se_release` gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseRequest {
    /// Every handle the generic tools keep.
    All,
    /// These, 1 to [`MAX_RELEASE_HANDLES`], without repeats.
    Handles(Vec<HandleText>),
}

/// The outcome of `se_release`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseOutcome {
    /// Nothing was released (a handle was not one the generic tools keep).
    Refused(GenericRefusal),
    /// The handles were given back.
    Released {
        /// How many were given back.
        released: usize,
        /// How many the generic tools still keep.
        kept: usize,
    },
}

/// The check a generic call runs on the target's live type identity before anything is sent:
/// the index lookup, the argument check and the permission mode. It answers how to send the
/// by-reference parameters ([`CallPlan::default`] when there are none).
pub type MemberCheck<'a> = &'a dyn Fn(&ObjectType) -> Result<CallPlan, GenericRefusal>;

#[cfg(test)]
mod tests;
