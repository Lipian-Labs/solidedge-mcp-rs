// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of `se_get`, `se_call` and `se_release` (issue #37).
//!
//! # A call
//!
//! 1. The arguments' handles and a handle target must be ones the generic tools keep
//!    ([`Kept`]); a gone one is refused as stale, any other as unknown. Nothing is sent yet.
//! 2. The target is resolved: the application (the root), the active document
//!    (`Application.ActiveDocument`, a read-only property get, released after the call), or the
//!    kept handle.
//! 3. Its live type identity (type name and library) is read from its type information
//!    (`Session::type_identity`); an object without one is refused as unchecked.
//! 4. The caller's check runs on it (index lookup, argument types, permission mode).
//! 5. Only then the get or call is sent. A refusal of Solid Edge for the member or its
//!    arguments (member not found, argument count, type, parameter not found) is a refusal
//!    naming the argument when Solid Edge named one; an exception fails the call with Solid
//!    Edge's own description, as the modeling tools do.
//! 6. Objects in the answer are kept only when all of them fit under the cap; otherwise the
//!    reader releases them with everything else and the call is refused. Each kept object's
//!    type identity is read first, so an error there keeps nothing.
//!
//! # Members used
//!
//! `Application.ActiveDocument` only; everything else is what the client asked, after the
//! checks. Nothing else is read, put, saved or closed.

use se_com::automation::{AutomationError, Handle, Target, TypeIdentity, Value};

use super::{Automation, Object, Reader, degrades, fatal};
use crate::backend::BackendError;
use crate::backend::generic::refusal::MemberRef;
use crate::backend::generic::{
    CallKind, GenericAnswer, GenericArg, GenericOutcome, GenericRefusal, GenericRequest,
    GenericTarget, HandlePlace, HandleText, LiveReason, MemberCheck, ObjectType, ReleaseOutcome,
    ReleaseRequest, Scalar,
};

pub(super) use kept::Kept;
use kept::Lookup;

mod convert;
mod kept;

/// Why a call stopped: a refusal (an answer) or a failure (an error).
enum Stop {
    Refused(GenericRefusal),
    Failed(BackendError),
}

impl From<GenericRefusal> for Stop {
    fn from(refusal: GenericRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<BackendError> for Stop {
    fn from(error: BackendError) -> Self {
        Self::Failed(error)
    }
}

/// The target as resolved: what to send to, and the kept handle when it is one.
#[derive(Debug, Clone, Copy)]
struct Resolved {
    target: Target,
    kept: Option<Handle>,
}

/// A handle text as an argument or a target: the kept handle, or why not.
fn kept_handle(kept: &Kept, text: &HandleText, place: HandlePlace) -> Result<Handle, Stop> {
    match kept.lookup(text) {
        Lookup::Live(handle) => Ok(handle),
        Lookup::Gone => Err(GenericRefusal::StaleHandle { handle: text.clone() }.into()),
        Lookup::Unknown => {
            Err(GenericRefusal::UnknownHandle { handle: text.clone(), place }.into())
        }
    }
}

/// A plain value as sent.
fn scalar(value: &Scalar) -> Value {
    match value {
        Scalar::Bool(b) => Value::Bool(*b),
        Scalar::Int(n) => Value::Int(*n),
        Scalar::Number(f) => Value::Float(*f),
        Scalar::Text(t) => Value::Str(t.clone()),
    }
}

/// The arguments as sent, every handle checked first.
fn arguments(kept: &Kept, args: &[GenericArg]) -> Result<Vec<Value>, Stop> {
    let mut out = Vec::with_capacity(args.len());
    for (position, arg) in args.iter().enumerate() {
        out.push(match arg {
            GenericArg::Scalar(value) => scalar(value),
            GenericArg::Handle(text) => {
                Value::Object(kept_handle(kept, text, HandlePlace::Argument(position))?)
            }
            GenericArg::Missing => Value::MISSING,
            GenericArg::Null => Value::Nothing,
            GenericArg::Array(items) => Value::Array(items.iter().map(scalar).collect()),
        });
    }
    Ok(out)
}

/// The target to send to.
fn resolve<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &Kept,
    target: &GenericTarget,
) -> Result<Resolved, Stop> {
    match target {
        GenericTarget::Application => Ok(Resolved { target: Target::Root, kept: None }),
        GenericTarget::Handle(text) => {
            let handle = kept_handle(kept, text, HandlePlace::Target)?;
            Ok(Resolved { target: handle.into(), kept: Some(handle) })
        }
        GenericTarget::ActiveDocument => {
            match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
                Object::Some(doc) => Ok(Resolved { target: doc.into(), kept: None }),
                Object::Nothing => Err(GenericRefusal::NoActiveDocument.into()),
                Object::Unknown => Err(BackendError::Unsupported {
                    what: "the active document (Application.ActiveDocument)".to_owned(),
                }
                .into()),
            }
        }
    }
}

/// A kept handle that the session says is gone: dropped, and refused as stale.
fn gone(kept: &mut Kept, handle: Handle) -> Stop {
    kept.mark_gone(handle);
    let text = HandleText::parse(&handle.to_string());
    match text {
        Some(handle) => GenericRefusal::StaleHandle { handle }.into(),
        None => {
            BackendError::Failed { cause: format!("a kept handle has no text: {handle}") }.into()
        }
    }
}

/// The kept handle an error names as gone (stale, or its object went away), when there is one.
fn gone_handle(error: &AutomationError, resolved: Resolved, args: &[Value]) -> Option<Handle> {
    match error {
        AutomationError::StaleHandle { handle } => Some(*handle).filter(|h| {
            resolved.kept == Some(*h) || args.iter().any(|a| a.as_handle() == Some(*h))
        }),
        AutomationError::ObjectGone { .. } => resolved.kept,
        _ => None,
    }
}

/// `se_com`'s type identity in this crate's terms.
pub(super) fn object_type(identity: TypeIdentity) -> ObjectType {
    ObjectType { name: identity.name, library: identity.library }
}

/// The live type identity of the target; `None` when it offers none.
fn identity<A: Automation>(
    reader: &Reader<'_, A>,
    kept: &mut Kept,
    resolved: Resolved,
) -> Result<Option<ObjectType>, Stop> {
    match reader.auto.type_identity(resolved.target) {
        Ok(identity) => Ok(identity.map(object_type)),
        Err(e) => match gone_handle(&e, resolved, &[]) {
            Some(handle) => Err(gone(kept, handle)),
            None => Err(fatal(e, "the target's type information").into()),
        },
    }
}

/// A refusal of Solid Edge for the member or its arguments, when `error` is one.
fn live_refusal(error: &AutomationError, at: &MemberRef) -> Option<GenericRefusal> {
    let (reason, argument) = match error {
        AutomationError::MemberNotFound { .. } => (LiveReason::MemberNotFound, None),
        AutomationError::BadArgumentCount { given, .. } => {
            (LiveReason::ArgumentCount { sent: *given }, None)
        }
        AutomationError::TypeMismatch { argument, .. } => (LiveReason::ArgumentType, *argument),
        AutomationError::ParameterNotFound { argument, .. } => {
            (LiveReason::ParameterNotFound, *argument)
        }
        _ => return None,
    };
    Some(GenericRefusal::LiveRefused { at: at.clone(), reason, argument })
}

/// What is sent, after the checks.
struct Asked<'a> {
    kind: CallKind,
    resolved: Resolved,
    at: &'a MemberRef,
    args: &'a [Value],
}

/// Sends the get or call; its objects are recorded by the reader.
fn send<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    asked: &Asked<'_>,
) -> Result<Value, Stop> {
    reader.reads = reader.reads.saturating_add(1);
    let (target, member) = (asked.resolved.target, asked.at.member.as_str());
    let answer = match asked.kind {
        CallKind::Get => reader.auto.get(target, member, asked.args),
        CallKind::Call => reader.auto.call(target, member, asked.args),
    };
    let error = match answer {
        Ok(value) => {
            reader.track(&value);
            return Ok(value);
        }
        Err(error) => error,
    };
    if let Some(refusal) = live_refusal(&error, asked.at) {
        return Err(refusal.into());
    }
    if let Some(handle) = gone_handle(&error, asked.resolved, asked.args) {
        return Err(gone(kept, handle));
    }
    let what = format!("{}.{member}", asked.at.object.name);
    if degrades(&error) {
        let code = error.hresult().map(|h| format!(" [HRESULT {h:#010X}]")).unwrap_or_default();
        return Err(BackendError::Failed { cause: format!("{what} failed: {error}{code}") }.into());
    }
    Err(fatal(error, &what).into())
}

/// A generic call and the check to run before it is sent.
#[derive(Clone, Copy)]
pub(super) struct Ask<'a> {
    /// The request.
    pub(super) request: &'a GenericRequest,
    /// The caller's check of the target's live type identity.
    pub(super) check: MemberCheck<'a>,
}

/// Runs one checked generic call (see the module docs).
fn call_checked<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    ask: Ask<'_>,
) -> Result<GenericAnswer, Stop> {
    let request = ask.request;
    let args = arguments(kept, &request.args)?;
    let resolved = resolve(reader, kept, &request.target)?;
    let target_type = identity(reader, kept, resolved)?
        .ok_or_else(|| GenericRefusal::Unchecked { target: request.target.clone() })?;
    (ask.check)(&target_type)?;
    let at = MemberRef { object: target_type.clone(), member: request.member.clone() };
    let asked = Asked { kind: request.kind, resolved, at: &at, args: &args };
    let value = send(reader, kept, &asked)?;
    let value = convert::keep(reader, kept, value)?;
    Ok(GenericAnswer { target_type, value, kept: kept.len() })
}

/// `se_get` or `se_call` on the session.
pub(super) fn call<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    ask: Ask<'_>,
) -> Result<GenericOutcome, BackendError> {
    match call_checked(reader, kept, ask) {
        Ok(answer) => Ok(GenericOutcome::Answered(answer)),
        Err(Stop::Refused(refusal)) => Ok(GenericOutcome::Refused(refusal)),
        Err(Stop::Failed(error)) => Err(error),
    }
}

/// `se_release`: every kept handle, or the named ones (all must be kept or gone; a gone one
/// counts as given back already).
pub(super) fn release<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    request: &ReleaseRequest,
) -> ReleaseOutcome {
    let chosen = match request {
        ReleaseRequest::All => kept.take_all(),
        ReleaseRequest::Handles(texts) => {
            let mut chosen = Vec::with_capacity(texts.len());
            for text in texts {
                match kept.lookup(text) {
                    Lookup::Live(handle) => chosen.push(handle),
                    Lookup::Gone => {}
                    Lookup::Unknown => {
                        let place = HandlePlace::Release;
                        let refusal = GenericRefusal::UnknownHandle { handle: text.clone(), place };
                        return ReleaseOutcome::Refused(refusal);
                    }
                }
            }
            chosen
        }
    };
    for handle in &chosen {
        kept.mark_gone(*handle);
        // A release the busy worker refuses is retried by the next call.
        reader.release(*handle);
    }
    ReleaseOutcome::Released { released: chosen.len(), kept: kept.len() }
}

#[cfg(test)]
mod tests;
