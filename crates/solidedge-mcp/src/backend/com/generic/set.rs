// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of `se_set` (issue #91): one property put, checked first, with the property read
//! before and after it.
//!
//! # A put
//!
//! 1. A handle given as the value must be one the generic tools keep ([`Kept`]), checked as an
//!    argument of `se_call` is; nothing is sent yet.
//! 2. The target is resolved and its live type identity read, as for `se_get`; an object without
//!    one is refused as unchecked.
//! 3. The caller's check runs on it (index lookup, value type, deny rule).
//! 4. When the property can be read, it is read (`before`). A read Solid Edge refuses or fails
//!    is told in the answer and does not stop the put; a lost connection, a timeout or a target
//!    that is gone stops it. An object read back is not kept: its type is read and its handle
//!    given back at once.
//! 5. A dry run ends here. Otherwise the put is sent (`DISPATCH_PROPERTYPUT`, never by
//!    reference); Solid Edge refusing it is a refusal and an exception a failure, as for
//!    `se_call`.
//! 6. The property is read again (`now`), the same way.

use se_com::automation::{Target, Value};

use super::super::{Automation, Reader, degrades, fatal};
use super::sending::Sending;
use super::{
    Asked, Kept, Resolved, Stop, convert, identity, kept_handle, object_type, resolve, scalar,
    send,
};
use crate::backend::BackendError;
use crate::backend::generic::refusal::MemberRef;
use crate::backend::generic::{
    CallKind, GenericArg, GenericRefusal, HandlePlace, Reading, SetAnswer, SetCheck, SetOutcome,
    SetRefusal, SetRequest,
};

/// What a reading says of a value that holds objects inside an array.
const HOLDS_OBJECTS: &str = "it is an array that holds objects, which is not shown";

/// A put and the check to run before anything is read or sent.
#[derive(Clone, Copy)]
pub(in crate::backend::com) struct SetAsk<'a> {
    /// The request.
    pub(in crate::backend::com) request: &'a SetRequest,
    /// The caller's check of the target's live type identity.
    pub(in crate::backend::com) check: SetCheck<'a>,
}

/// The property a put addresses, after the checks.
struct Put<'a> {
    resolved: Resolved,
    at: &'a MemberRef,
    readable: bool,
}

/// The value as sent, a handle checked as an argument of `se_call` is; `None` for anything that
/// is not one value (the check refuses it).
fn sent_value(kept: &Kept, value: &GenericArg) -> Result<Option<Value>, Stop> {
    Ok(match value {
        GenericArg::Scalar(plain) => Some(scalar(plain)),
        GenericArg::Handle(text) => {
            Some(Value::Object(kept_handle(kept, text, HandlePlace::Value)?))
        }
        GenericArg::Null => Some(Value::Nothing),
        _ => None,
    })
}

/// What a read answered, as a reading: an object by its type (its handle given back now), a
/// plain value, or an array holding objects (given back too) by a sentence.
fn reading<A: Automation>(reader: &mut Reader<'_, A>, value: Value) -> Result<Reading, Stop> {
    if let Value::Object(handle) = value {
        let identity = reader.auto.type_identity(Target::Object(handle));
        reader.release(handle);
        return match identity {
            Ok(found) => Ok(Reading::Object(found.map(object_type))),
            Err(e) if degrades(&e) => Ok(Reading::Object(None)),
            Err(e) => Err(fatal(e, "the type information of the value read").into()),
        };
    }
    let mut held = Vec::new();
    convert::objects(&value, &mut held);
    if held.is_empty() {
        return Ok(Reading::Value(convert::plain_only(value)));
    }
    held.into_iter().for_each(|handle| reader.release(handle));
    Ok(Reading::Failed(HOLDS_OBJECTS.to_owned()))
}

/// Reads the property, or says it cannot be read. A read Solid Edge refuses or fails is the
/// reading's; anything else stops the put.
fn read<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    put: &Put<'_>,
) -> Result<Reading, Stop> {
    if !put.readable {
        return Ok(Reading::NotReadable);
    }
    let none = Sending::Plain(Vec::new());
    let asked = Asked { kind: CallKind::Get, resolved: put.resolved, at: put.at, args: &none };
    match send(reader, kept, &asked) {
        Ok((value, _)) => reading(reader, value),
        Err(stop @ Stop::Refused(GenericRefusal::StaleHandle { .. })) => Err(stop),
        Err(Stop::Refused(refusal)) => Ok(Reading::Failed(refusal.to_string())),
        Err(Stop::Failed(BackendError::Failed { cause })) => Ok(Reading::Failed(cause)),
        Err(stop) => Err(stop),
    }
}

/// Sends the put of `value`.
fn send_put<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    (put, value): (&Put<'_>, Value),
) -> Result<(), Stop> {
    let sending = Sending::Plain(vec![value]);
    let asked = Asked { kind: CallKind::Set, resolved: put.resolved, at: put.at, args: &sending };
    send(reader, kept, &asked).map(|_| ())
}

/// Runs one checked put (see the module docs).
fn set_checked<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    ask: SetAsk<'_>,
) -> Result<SetAnswer, Stop> {
    let request = ask.request;
    let value = sent_value(kept, &request.value)?;
    let resolved = resolve(reader, kept, &request.target)?;
    let target_type = identity(reader, kept, resolved)?
        .ok_or_else(|| GenericRefusal::Unchecked { target: request.target.clone() })?;
    let plan = (ask.check)(&target_type)?;
    let given = request.value.kind_word();
    let value = value.ok_or_else(|| GenericRefusal::from(SetRefusal::NotOneValue { given }))?;
    let at = MemberRef { object: target_type.clone(), member: request.member.clone() };
    let put = Put { resolved, at: &at, readable: plan.readable };
    let before = read(reader, kept, &put)?;
    if request.dry_run {
        return Ok(SetAnswer { target_type, before, now: None });
    }
    send_put(reader, kept, (&put, value))?;
    let now = read(reader, kept, &put)?;
    Ok(SetAnswer { target_type, before, now: Some(now) })
}

/// `se_set` on the session.
pub(in crate::backend::com) fn set<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    ask: SetAsk<'_>,
) -> Result<SetOutcome, BackendError> {
    match set_checked(reader, kept, ask) {
        Ok(answer) => Ok(SetOutcome::Done(answer)),
        Err(Stop::Refused(refusal)) => Ok(SetOutcome::Refused(refusal)),
        Err(Stop::Failed(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests;
