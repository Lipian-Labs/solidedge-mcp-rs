// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`GenericRefusal`]: every reason a generic call is not sent, or is refused by Solid Edge,
//! each with a hand-written sentence ([`fmt::Display`]) that says what to do instead.

use std::fmt;

use super::policy::READ_ONLY_METHODS;
use super::set::SetRefusal;
use super::{CallKind, GenericTarget, HandleText, MAX_KEPT_HANDLES, ObjectType};
use crate::mode::{MODE_ENV, Mode};

/// A member of a live object's type: what most refusals are about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRef {
    /// The object's type.
    pub object: ObjectType,
    /// The member name as asked.
    pub member: String,
}

impl fmt::Display for MemberRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{} (library {})", self.object.name, self.member, self.object.library)
    }
}

/// One parameter of a member, by 0-based position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamRef {
    /// Its 0-based position.
    pub position: usize,
    /// Its name; empty when the type library gives none.
    pub name: String,
}

impl ParamRef {
    /// "argument 2 (Name)", as inside a sentence.
    fn words(&self) -> String {
        let at = self.position.saturating_add(1);
        if self.name.is_empty() {
            format!("argument {at}")
        } else {
            format!("argument {at} ({})", self.name)
        }
    }
}

impl fmt::Display for ParamRef {
    /// "Argument 2 (Name)", as at the start of a sentence.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let words = self.words();
        let rest = words.strip_prefix("argument").unwrap_or(&words);
        write!(f, "Argument{rest}")
    }
}

/// Where a handle the generic tools do not keep was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandlePlace {
    /// As `target`.
    Target,
    /// As the argument at this 0-based position.
    Argument(usize),
    /// As `se_set`'s `value`.
    Value,
    /// To `se_release`.
    Release,
}

/// What the index says a member is, when it is not what the tool needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundKind {
    /// A method.
    Method,
    /// A property that can be read.
    Property,
    /// A property that can only be written.
    WriteOnlyProperty,
    /// A property with no `put` accessor, asked with `se_set`.
    ReadOnlyProperty,
    /// An event.
    Event,
    /// A constant.
    Constant,
}

/// Which list of the permission mode refused a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Not on the list of methods known to change nothing (`readonly` and `engineer`).
    ReadOnlyList,
    /// Matched by the rule of methods never called (every mode).
    DenyList,
}

/// How the running Solid Edge refused a member the index knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveReason {
    /// It has no such member for this access.
    MemberNotFound,
    /// It does not take this many arguments.
    ArgumentCount {
        /// How many were sent.
        sent: usize,
    },
    /// An argument has a type or value it does not take.
    ArgumentType,
    /// It did not find an argument.
    ParameterNotFound,
}

/// Why a generic call was not sent, or was refused by Solid Edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenericRefusal {
    /// A well-formed handle the generic tools do not keep.
    UnknownHandle {
        /// The handle.
        handle: HandleText,
        /// Where it was given.
        place: HandlePlace,
    },
    /// A kept handle whose object is gone (released, closed, or from before a reconnect); it
    /// was dropped.
    StaleHandle {
        /// The handle.
        handle: HandleText,
    },
    /// `active_document` with no document active.
    NoActiveDocument,
    /// The target offers no type information.
    Unchecked {
        /// The target.
        target: GenericTarget,
    },
    /// The index does not know the member on this type.
    NotInIndex(MemberRef),
    /// The index knows the member only from help pages.
    HelpOnly(MemberRef),
    /// The type library marks the member restricted.
    Restricted(MemberRef),
    /// The member is not what the tool needs.
    WrongKind {
        /// The member.
        at: MemberRef,
        /// The tool asked.
        kind: CallKind,
        /// What the member is.
        found: FoundKind,
    },
    /// The member takes a variable number of arguments.
    VariableArguments(MemberRef),
    /// A property with a by-reference parameter, asked with `se_get`.
    ByReference {
        /// The member.
        at: MemberRef,
        /// The parameter.
        param: ParamRef,
    },
    /// Fewer arguments than the required parameters.
    TooFewArguments {
        /// The member.
        at: MemberRef,
        /// How many parameters are required.
        required: usize,
        /// How many arguments were given.
        given: usize,
    },
    /// More arguments than all parameters.
    TooManyArguments {
        /// The member.
        at: MemberRef,
        /// How many parameters there are.
        most: usize,
        /// How many arguments were given.
        given: usize,
    },
    /// `{"missing": true}` for a required parameter.
    MissingRequired {
        /// The member.
        at: MemberRef,
        /// The parameter.
        param: ParamRef,
    },
    /// An argument that does not fit its parameter's declared type.
    ArgumentType {
        /// The member (boxed to keep the refusal small).
        at: Box<MemberRef>,
        /// The parameter.
        param: ParamRef,
        /// The declared type, as the index writes it.
        type_text: String,
        /// What that type takes, in words.
        expected: &'static str,
        /// What was given, in words.
        given: &'static str,
    },
    /// `{"out": true}` for a parameter that is not an output.
    NotAnOutput {
        /// The member.
        at: Box<MemberRef>,
        /// The parameter.
        param: ParamRef,
    },
    /// A value for an `out` parameter, which takes `{"out": true}`.
    OutputNeeded {
        /// The member.
        at: Box<MemberRef>,
        /// The parameter.
        param: ParamRef,
    },
    /// An `out` or `in out` parameter whose declared type cannot be passed by reference.
    UnsupportedOutput {
        /// The member.
        at: Box<MemberRef>,
        /// The parameter.
        param: ParamRef,
        /// The declared type, as the index writes it.
        type_text: String,
    },
    /// A parameter whose declared type these tools cannot pass.
    UnsupportedType {
        /// The member.
        at: Box<MemberRef>,
        /// The parameter.
        param: ParamRef,
        /// The declared type, as the index writes it.
        type_text: String,
    },
    /// The permission mode does not let `se_call` run this method.
    NotAllowed {
        /// The method name.
        member: String,
        /// The mode.
        mode: Mode,
        /// Which list refused it.
        rule: Rule,
    },
    /// The answer's objects would pass [`MAX_KEPT_HANDLES`]; they were given back.
    CapReached {
        /// How many handles were kept before.
        kept: usize,
        /// How many objects the answer held.
        more: usize,
    },
    /// The API index could not be read during the check.
    IndexFailed {
        /// What failed.
        cause: String,
    },
    /// The running Solid Edge refused a member the index knows.
    LiveRefused {
        /// The member.
        at: MemberRef,
        /// How.
        reason: LiveReason,
        /// The 0-based argument it named, when it named one.
        argument: Option<usize>,
    },
    /// A refusal of `se_set` alone.
    Set(SetRefusal),
}

/// "1 argument" or "N arguments".
fn arguments(n: usize) -> String {
    if n == 1 { "1 argument".to_owned() } else { format!("{n} arguments") }
}

/// The sentence for a member of the wrong kind.
fn wrong_kind(at: &MemberRef, kind: CallKind, found: FoundKind) -> String {
    match (kind, found) {
        (CallKind::Get | CallKind::Set, FoundKind::Method) => {
            format!("{at} is a method, not a property: use se_call.")
        }
        (
            CallKind::Call,
            FoundKind::Property | FoundKind::WriteOnlyProperty | FoundKind::ReadOnlyProperty,
        ) => format!("{at} is a property, not a method: use se_get."),
        (_, FoundKind::WriteOnlyProperty) => format!(
            "{at} is a property that can only be written: se_get cannot read it, se_set (full \
             mode) writes it."
        ),
        (_, FoundKind::ReadOnlyProperty) => format!(
            "{at} has no put accessor in the type library, so se_set does not write it; nothing \
             was sent. se_get reads it."
        ),
        (_, FoundKind::Event) => format!("{at} is an event; events cannot be read or called."),
        (_, FoundKind::Constant) => {
            format!("{at} is a constant; se_api_type or se_api_enum shows its value.")
        }
        (_, FoundKind::Method | FoundKind::Property) => {
            format!("{at} cannot be reached with {}.", kind.tool())
        }
    }
}

/// The sentence for a refusal of the running Solid Edge.
fn live_refused(at: &MemberRef, reason: LiveReason, argument: Option<usize>) -> String {
    let which = |what: &str| match argument {
        Some(at) => format!("argument {} {what}", at.saturating_add(1)),
        None => format!("an argument {what}"),
    };
    let why = match reason {
        LiveReason::MemberNotFound => "it has no such member for this access".to_owned(),
        LiveReason::ArgumentCount { sent } => format!("it does not take {}", arguments(sent)),
        LiveReason::ArgumentType => which("has a type or value it does not take"),
        LiveReason::ParameterNotFound => which("was not found"),
    };
    format!("The API index knows {at}, but the running Solid Edge refused it: {why}.")
}

/// The sentence for a method the permission mode does not allow.
fn not_allowed(member: &str, mode: Mode, rule: Rule) -> String {
    match rule {
        Rule::ReadOnlyList => format!(
            "In {} mode se_call runs only methods known to change nothing ({}); {member} is not \
             one of them. Set {MODE_ENV}=full in the MCP client's configuration to call other \
             methods.",
            mode.as_str(),
            READ_ONLY_METHODS.join(", ")
        ),
        Rule::DenyList => format!(
            "se_call never runs {member}, and no mode allows it ({} mode now). It does not open, \
             save, close, export or print documents, show file dialogs, end Solid Edge, change \
             application settings, or run macros or commands. Use se_open, se_save, se_close and \
             se_export for documents.",
            mode.as_str()
        ),
    }
}

/// The sentence for a handle the generic tools do not keep.
fn unknown_handle(handle: &HandleText, place: HandlePlace) -> String {
    let given = match place {
        HandlePlace::Target => " (given as `target`)".to_owned(),
        HandlePlace::Argument(at) => format!(" (given as argument {})", at.saturating_add(1)),
        HandlePlace::Value => " (given as `value`)".to_owned(),
        HandlePlace::Release => String::new(),
    };
    format!(
        "{handle}{given} is not a handle se_get or se_call kept. Only objects those tools \
         returned are taken here; read the object with se_get or se_call first."
    )
}

fn stale_handle(handle: &HandleText) -> String {
    format!(
        "Not found: the object behind {handle} is gone (released, closed, or from before Solid \
         Edge was attached again). Read it again with se_get or se_call; the old handle was \
         dropped."
    )
}

fn not_in_index(at: &MemberRef) -> String {
    format!(
        "The API index does not know a member \"{}\" on {}; nothing was sent. se_api_type with \
         name \"{}\" and library \"{}\" lists its members.",
        at.member, at.object, at.object.name, at.object.library
    )
}

fn by_reference(at: &MemberRef, param: &ParamRef) -> String {
    format!(
        "{at} has an output parameter passed by reference ({}); se_get does not pass those, so \
         nothing was sent. Outputs come back from methods, with se_call.",
        param.words()
    )
}

fn cap_reached(kept: usize, more: usize) -> String {
    format!(
        "The answer holds {more} object(s), but {kept} of the {MAX_KEPT_HANDLES} handles se_get \
         and se_call keep are in use; the objects were given back, not kept. Call se_release \
         (with `handles`, or `all: true`), then try again."
    )
}

/// "needs at least" or "takes at most" `counts.0` arguments, with `counts.1` given.
fn argument_count(at: &MemberRef, bound: &str, counts: (usize, usize)) -> String {
    let (limit, given) = counts;
    format!("{at} {bound} {}; {given} given. se_api_member shows its parameters.", arguments(limit))
}

impl GenericRefusal {
    /// The hand-written sentence.
    fn sentence(&self) -> String {
        match self {
            Self::UnknownHandle { handle, place } => unknown_handle(handle, *place),
            Self::StaleHandle { handle } => stale_handle(handle),
            Self::NoActiveDocument => NO_ACTIVE_DOCUMENT.to_owned(),
            Self::Unchecked { target } => format!("The target ({target}) {UNCHECKED}"),
            Self::NotInIndex(at) => not_in_index(at),
            Self::HelpOnly(at) => format!("{at} {HELP_ONLY}"),
            Self::Restricted(at) => format!("{at} {RESTRICTED}"),
            Self::WrongKind { at, kind, found } => wrong_kind(at, *kind, *found),
            Self::VariableArguments(at) => format!("{at} {VARIABLE_ARGUMENTS}"),
            Self::ByReference { at, param } => by_reference(at, param),
            Self::TooFewArguments { at, required, given } => {
                argument_count(at, "needs at least", (*required, *given))
            }
            Self::TooManyArguments { at, most, given } => {
                argument_count(at, "takes at most", (*most, *given))
            }
            Self::MissingRequired { at, param } => format!("{param} of {at} {MISSING_REQUIRED}"),
            Self::ArgumentType { at, param, type_text, expected, given } => format!(
                "{param} of {at} is declared {type_text} and takes {expected}; {given} was given."
            ),
            Self::UnsupportedType { at, param, type_text } => {
                format!("{param} of {at} is declared {type_text}{UNSUPPORTED_TYPE}")
            }
            Self::NotAnOutput { at, param } => format!("{param} of {at} {NOT_AN_OUTPUT}"),
            Self::OutputNeeded { at, param } => format!("{param} of {at} {OUTPUT_NEEDED}"),
            Self::UnsupportedOutput { at, param, type_text } => {
                format!("{param} of {at} is an output declared {type_text}{UNSUPPORTED_OUTPUT}")
            }
            Self::NotAllowed { member, mode, rule } => not_allowed(member, *mode, *rule),
            Self::CapReached { kept, more } => cap_reached(*kept, *more),
            Self::IndexFailed { cause } => {
                format!("Reading the API index failed ({cause}); nothing was sent.")
            }
            Self::LiveRefused { at, reason, argument } => live_refused(at, *reason, *argument),
            Self::Set(refusal) => refusal.to_string(),
        }
    }
}

const NO_ACTIVE_DOCUMENT: &str = "No document is active in Solid Edge, so `active_document` \
                                  names nothing. Open or activate one, or use `application`.";
const UNCHECKED: &str = "offers no type information, so its members cannot be checked against \
                         the API index; nothing was sent.";
const HELP_ONLY: &str = "is known only from the help pages, so there is no signature to check \
                         the arguments against; nothing was sent.";
const RESTRICTED: &str = "is marked restricted in the type library (not meant for automation \
                          clients); nothing was sent.";
const VARIABLE_ARGUMENTS: &str =
    "takes a variable number of arguments, which these tools do not pass yet.";
const MISSING_REQUIRED: &str =
    "is required; {\"missing\": true} leaves out optional arguments only.";
const UNSUPPORTED_TYPE: &str = ", a type these tools cannot pass yet; nothing was sent.";
const NOT_AN_OUTPUT: &str =
    "is not an output; {\"out\": true} is taken only for out and in out parameters.";
const OUTPUT_NEEDED: &str = "is an output: give {\"out\": true} for it ({\"missing\": true} when \
                             it is optional); its value comes back in the answer.";
const UNSUPPORTED_OUTPUT: &str = ", a type these tools cannot pass by reference; nothing was sent.";

impl fmt::Display for GenericRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sentence())
    }
}
