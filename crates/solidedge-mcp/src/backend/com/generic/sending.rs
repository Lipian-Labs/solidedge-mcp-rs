// SPDX-License-Identifier: MIT OR Apache-2.0
//! The arguments of a checked generic call as sent: plain values, or, when the check answered
//! by-reference parameters ([`CallPlan`]), `se_com` arguments with each of those passed by
//! reference as the type the plan names, from `{"out": true}` or a start value.
//!
//! An input array of objects the plan names is sent as a typed array of objects
//! ([`Value::ObjectArray`]), an empty one too (it arrives as a plain empty array). A start value
//! of an `in out` array is an array of values for `se_com`, so an array of objects given there
//! becomes an array of object values. An input array of plain values the plan names is sent as
//! a typed array of its element type ([`Value::TypedArray`]): Solid Edge refuses an array of
//! `VARIANT`s there.

use se_com::automation::{Argument, ByRef, ByRefKind, Value};

use crate::backend::generic::refusal::{MemberRef, ParamRef};
use crate::backend::generic::{CallKind, CallPlan, GenericRefusal};

/// The arguments as sent.
pub(super) enum Sending {
    /// No by-reference parameter: plain values, as `Session::get` and `Session::call` take them.
    Plain(Vec<Value>),
    /// Some by reference, for `Session::call_by_ref`.
    ByRef(Vec<Argument>),
}

/// `{"out": true}` at `position`, which the plan does not send by reference.
fn not_an_output(at: &MemberRef, position: usize) -> GenericRefusal {
    let param = ParamRef { position, name: String::new() };
    GenericRefusal::NotAnOutput { at: Box::new(at.clone()), param }
}

/// `value` at an input array of objects: an empty plain array becomes an empty array of objects.
fn object_array(value: Option<Value>) -> Option<Value> {
    match value {
        Some(Value::Array(items)) if items.is_empty() => Some(Value::ObjectArray(Vec::new())),
        other => other,
    }
}

/// The start value of a by-reference parameter of `kind`: an array of objects for an array
/// becomes an array of object values, as `se_com` takes array start values.
fn start_value(kind: ByRefKind, start: Option<Value>) -> Option<Value> {
    match start {
        Some(Value::ObjectArray(handles)) if kind.array => {
            Some(Value::Array(handles.into_iter().map(Value::Object).collect()))
        }
        other => other,
    }
}

/// The value at `position` as `plan` sends it: an input array of objects as one, an input
/// array of plain values as a typed array of its element type.
fn shape(plan: &CallPlan, position: usize, value: Option<Value>) -> Option<Value> {
    if plan.object_arrays.contains(&position) {
        return object_array(value);
    }
    let typed = plan.typed_arrays.iter().find(|array| array.position == position);
    match (typed, value) {
        (Some(array), Some(Value::Array(items))) => {
            Some(Value::TypedArray { element: array.element, items })
        }
        (_, value) => value,
    }
}

/// `values` with each input array of `plan` sent as its type.
fn shaped(values: Vec<Option<Value>>, plan: &CallPlan) -> Vec<Option<Value>> {
    let each = values.into_iter().enumerate();
    each.map(|(position, value)| shape(plan, position, value)).collect()
}

impl Sending {
    /// The arguments of a `kind` call under `plan`; `values` holds `None` for `{"out": true}`.
    ///
    /// The check refuses `{"out": true}` for a parameter that is not an output, and every
    /// by-reference parameter of a get; a check that let either through is refused here too,
    /// so nothing is sent with a type the index did not give.
    pub(super) fn new(
        kind: CallKind,
        values: Vec<Option<Value>>,
        (plan, at): (&CallPlan, &MemberRef),
    ) -> Result<Self, GenericRefusal> {
        let values = shaped(values, plan);
        if plan.outputs.is_empty() {
            let mut plain = Vec::with_capacity(values.len());
            for (position, value) in values.into_iter().enumerate() {
                plain.push(value.ok_or_else(|| not_an_output(at, position))?);
            }
            return Ok(Self::Plain(plain));
        }
        if let (CallKind::Get, Some(output)) = (kind, plan.outputs.first()) {
            let param = ParamRef { position: output.position, name: output.name.clone() };
            return Err(GenericRefusal::ByReference { at: at.clone(), param });
        }
        let mut args = Vec::with_capacity(values.len());
        for (position, value) in values.into_iter().enumerate() {
            args.push(match (plan.output_at(position), value) {
                (Some(output), start) => {
                    let start = start_value(output.kind, start);
                    Argument::ByRef(ByRef { kind: output.kind, start })
                }
                (None, Some(value)) => Argument::Value(value),
                (None, None) => return Err(not_an_output(at, position)),
            });
        }
        Ok(Self::ByRef(args))
    }

    /// Every value sent, start values included, to find a handle an error names.
    pub(super) fn values(&self) -> Vec<Value> {
        match self {
            Self::Plain(values) => values.clone(),
            Self::ByRef(args) => args
                .iter()
                .filter_map(|arg| match arg {
                    Argument::Value(value) => Some(value.clone()),
                    Argument::ByRef(byref) => byref.start.clone(),
                })
                .collect(),
        }
    }
}
