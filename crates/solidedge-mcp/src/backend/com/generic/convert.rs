// SPDX-License-Identifier: MIT OR Apache-2.0
//! A generic call's answer in plain data, its objects kept: all of them when they fit under
//! the cap, none otherwise.

use se_com::automation::{Handle, Target, Value};

use super::super::{Automation, Reader, degrades, fatal};
use super::{Kept, Stop, object_type};
use crate::backend::BackendError;
use crate::backend::generic::{GenericRefusal, GenericValue, HandleText, KeptObject, ObjectType};

/// One object of the answer, ready to keep.
struct Found {
    handle: Handle,
    text: HandleText,
    object_type: Option<ObjectType>,
}

/// Every object in `value`, in order.
pub(super) fn objects(value: &Value, out: &mut Vec<Handle>) {
    match value {
        Value::Object(handle) => out.push(*handle),
        Value::ObjectArray(handles) => out.extend(handles),
        Value::Array(items) | Value::TypedArray { items, .. } => {
            items.iter().for_each(|item| objects(item, out));
        }
        _ => {}
    }
}

/// An answer's object with its type identity; one without type information has none.
fn found<A: Automation>(reader: &Reader<'_, A>, handle: Handle) -> Result<Found, BackendError> {
    let text = HandleText::parse(&handle.to_string()).ok_or_else(|| BackendError::Failed {
        cause: format!("an object handle has no usable text: {handle}"),
    })?;
    let object_type = match reader.auto.type_identity(Target::Object(handle)) {
        Ok(identity) => identity.map(object_type),
        Err(e) if degrades(&e) => None,
        Err(e) => return Err(fatal(e, "the type information of an object in the answer")),
    };
    Ok(Found { handle, text, object_type })
}

/// The kept object for `handle`.
fn kept_object(handle: Handle, found: &[Found]) -> GenericValue {
    match found.iter().find(|f| f.handle == handle) {
        Some(f) => GenericValue::Object(KeptObject {
            handle: f.text.clone(),
            object_type: f.object_type.clone(),
        }),
        None => GenericValue::Nothing,
    }
}

/// `value` in plain data, its objects as kept objects.
fn plain(value: Value, found: &[Found]) -> GenericValue {
    match value {
        Value::Empty => GenericValue::Empty,
        Value::Null => GenericValue::Null,
        Value::Nothing => GenericValue::Nothing,
        Value::Bool(b) => GenericValue::Bool(b),
        Value::Int(n) => GenericValue::Int(n),
        Value::Float(f) => GenericValue::Number(f),
        Value::Str(s) => GenericValue::Text(s),
        Value::Date(d) => GenericValue::Date(d.0),
        Value::Currency(c) => GenericValue::Currency(c.to_string()),
        Value::Decimal(d) => GenericValue::Decimal(d.to_string()),
        Value::Error(code) => GenericValue::ErrorCode(code),
        Value::Object(handle) => kept_object(handle, found),
        Value::Array(items) | Value::TypedArray { items, .. } => {
            GenericValue::Array(items.into_iter().map(|item| plain(item, found)).collect())
        }
        Value::ObjectArray(handles) => GenericValue::Array(
            handles.into_iter().map(|handle| kept_object(handle, found)).collect(),
        ),
    }
}

/// `value`, which holds no object, in plain data (`se_set`'s readings).
pub(super) fn plain_only(value: Value) -> GenericValue {
    plain(value, &[])
}

/// `values` (a return value and its outputs) in plain data with every object kept, or a
/// refusal when they do not all fit (the reader then releases them with the rest of the call).
pub(super) fn keep<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    values: Vec<Value>,
) -> Result<Vec<GenericValue>, Stop> {
    let mut handles = Vec::new();
    values.iter().for_each(|value| objects(value, &mut handles));
    if handles.len() > kept.room() {
        return Err(GenericRefusal::CapReached { kept: kept.len(), more: handles.len() }.into());
    }
    let mut all = Vec::with_capacity(handles.len());
    for handle in handles {
        all.push(found(reader, handle)?);
    }
    for object in &all {
        reader.keep(object.handle);
        kept.add(object.handle);
    }
    Ok(values.into_iter().map(|value| plain(value, &all)).collect())
}
