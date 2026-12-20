// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit of a variable, for `se_variable_set`: read before the change, to refuse a value
//! outside it or a limit that would not hold the entry's value; removed before the change when
//! a new one replaces it; put after the change; read back. And the entries a limit held back
//! after the change.
//!
//! # Members used
//!
//! A variable: `HasVariableLimit(out has, out kind)`, `GetValueRangeValues(out low, out
//! condition, out high)`, `SetValueRangeValues(low, condition, high)`,
//! `GetValueDiscreteValues(out values)`, `SetValueDiscreteValues(values)`,
//! `ClearLimitsOrDiscreteValues()` and `GetValueOutOfRange()` (methods), and `Value` (get). The
//! outputs go by reference typed as declared: a `VT_BOOL` and a `VT_I4`; two `VT_R8` around a
//! `VT_I4`; an array of `VT_R8`. The list is sent as a typed array of `VT_R8`.
//!
//! Measured on Solid Edge 2026: `HasVariableLimit` answers (false, 0) for none, (true, 2) for a
//! range and (true, 1) for a list; a named dimension has no such member, so an entry that does
//! not answer is given no limit. An edit to a value outside the limit raises no error and keeps
//! the old value. A variable driven by a formula keeps its limit: when the formula's result
//! falls outside, `Value` keeps the last good value and `GetValueOutOfRange` answers the value
//! refused (the value itself when nothing was refused).

use se_com::automation::{Argument, ByRef, ByRefElement, ByRefKind, Handle, Target, Value};

use super::super::naming::{Refused, attempt};
use super::{Place, entry_state, translate};
use crate::backend::BackendError;
use crate::backend::com::properties::call_value;
use crate::backend::com::{Act, Automation, Reader, degrades, fatal};
use crate::backend::constraints::VALUE_TOLERANCE;
use crate::backend::variable_set::limits::{Limit, Range, database};
use crate::backend::variable_set::{
    Change, EntryState, HeldBack, LimitAsk, LimitBlock, LimitDone, LimitPut, LimitState,
    VariableSetSpec,
};

/// The kind `HasVariableLimit` answers for a list of allowed values.
const KIND_LIST: i64 = 1;
/// The kind it answers for a range.
const KIND_RANGE: i64 = 2;
/// Whether an entry has a limit, and which.
const HAS_LIMIT: (&str, &str) = ("HasVariableLimit", "Variable.HasVariableLimit");
/// A range's two ends and its condition.
const RANGE_VALUES: (&str, &str) = ("GetValueRangeValues", "Variable.GetValueRangeValues");
/// A list's values.
const LIST_VALUES: (&str, &str) = ("GetValueDiscreteValues", "Variable.GetValueDiscreteValues");

/// One by-reference output, sent empty.
fn output(element: ByRefElement, array: bool) -> Argument {
    Argument::ByRef(ByRef { kind: ByRefKind { element, array }, start: None })
}

/// The method `(method, what)` with by-reference outputs on `entry`; its outputs, `None` when
/// not answered.
fn outputs<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
    ((method, what), args): ((&str, &str), &[Argument]),
) -> Result<Option<Vec<Value>>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    match reader.auto.call_by_ref(Target::from(entry), method, args) {
        Ok(answer) => {
            // Nothing here answers objects; any that came are released with the reader.
            reader.track(&answer.value);
            answer.outputs.iter().for_each(|o| reader.track(o));
            Ok(Some(answer.outputs))
        }
        Err(e) if degrades(&e) => Ok(None),
        Err(e) => Err(fatal(e, what)),
    }
}

/// `HasVariableLimit`: whether the entry has a limit, and its kind; `None` when not answered.
fn has_limit<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
) -> Result<Option<(bool, i64)>, BackendError> {
    let args = [output(ByRefElement::Bool, false), output(ByRefElement::I32, false)];
    let Some(answer) = outputs(reader, entry, (HAS_LIMIT, &args))? else { return Ok(None) };
    let has = match answer.first() {
        Some(Value::Bool(b)) => *b,
        Some(Value::Int(n)) => *n != 0,
        _ => return Ok(None),
    };
    Ok(match answer.get(1) {
        Some(Value::Int(kind)) => Some((has, *kind)),
        _ => None,
    })
}

/// The entry's limit as read.
pub(super) fn read_limit<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
) -> Result<LimitState, BackendError> {
    match has_limit(reader, entry)? {
        Some((false, _)) => Ok(LimitState::NoLimit),
        Some((true, KIND_RANGE)) => read_range(reader, entry),
        Some((true, KIND_LIST)) => read_list(reader, entry),
        _ => Ok(LimitState::Unread),
    }
}

fn read_range<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
) -> Result<LimitState, BackendError> {
    let number = || output(ByRefElement::F64, false);
    let args = [number(), output(ByRefElement::I32, false), number()];
    let Some(answer) = outputs(reader, entry, (RANGE_VALUES, &args))? else {
        return Ok(LimitState::Unread);
    };
    let range = match (answer.first(), answer.get(1), answer.get(2)) {
        (Some(Value::Float(low)), Some(Value::Int(condition)), Some(Value::Float(high))) => {
            Range::from_values(*low, *condition, *high)
        }
        _ => None,
    };
    Ok(range.map_or(LimitState::Unread, |r| LimitState::Limited(Limit::Range(r))))
}

fn read_list<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
) -> Result<LimitState, BackendError> {
    let args = [output(ByRefElement::F64, true)];
    let Some(answer) = outputs(reader, entry, (LIST_VALUES, &args))? else {
        return Ok(LimitState::Unread);
    };
    let Some(Value::Array(items)) = answer.first() else { return Ok(LimitState::Unread) };
    let values: Option<Vec<f64>> = items
        .iter()
        .map(|v| match v {
            Value::Float(f) => Some(*f),
            _ => None,
        })
        .collect();
    let values = values.filter(|v| !v.is_empty());
    Ok(values.map_or(LimitState::Unread, |v| LimitState::Limited(Limit::Allowed(v))))
}

/// Send `ask` to the entry `own`; what Solid Edge refused, in words, when it did.
fn send<A: Automation>(
    reader: &mut Reader<'_, A>,
    (entry, own): (Handle, &str),
    ask: &LimitAsk,
) -> Result<Option<String>, BackendError> {
    let (member, args, what) = match ask {
        LimitAsk::Clear => {
            ("ClearLimitsOrDiscreteValues", Vec::new(), "Variable.ClearLimitsOrDiscreteValues")
        }
        LimitAsk::Put { limit: Limit::Range(range), .. } => {
            let (low, condition, high) = range.values();
            let args = vec![Value::Float(low), Value::Int(condition), Value::Float(high)];
            ("SetValueRangeValues", args, "Variable.SetValueRangeValues")
        }
        LimitAsk::Put { limit: Limit::Allowed(values), .. } => {
            let items = values.iter().map(|v| Value::Float(*v)).collect();
            let args = vec![Value::TypedArray { element: ByRefElement::F64, items }];
            ("SetValueDiscreteValues", args, "Variable.SetValueDiscreteValues")
        }
    };
    Ok(match attempt(reader, Act::Call, Target::from(entry), (member, &args), what)? {
        Ok(Value::Object(handle)) => {
            reader.release(handle);
            None
        }
        Ok(_) => None,
        Err(Refused::Known(code)) => Some(format!("{what} was refused: {}", code.words(own))),
        Err(Refused::Other(text)) => Some(text),
    })
}

/// Whether `limit` holds the entry's value as read now.
fn check_value<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
    limit: &Limit,
) -> Result<Result<(), LimitBlock>, BackendError> {
    Ok(match reader.float(Target::from(entry), "Value", "Variable.Value")? {
        None => Err(LimitBlock::ValueUnread),
        Some(value) if !limit.holds(value) => Err(LimitBlock::WouldNotHold { value }),
        Some(_) => Ok(()),
    })
}

/// Our refusals before anything is sent; it only reads. A value is refused when it is outside
/// the entry's present limit; a limit asked when the entry does not answer what limit it has,
/// or, with no new value or formula, when it does not hold the entry's value. Answers whether
/// the entry's old limit is to be removed before the change: when a new limit or `clear_limit`
/// comes with a value or formula, so that the old one cannot hold the new value back. A new
/// variable has no limit yet.
pub(super) fn preflight<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<Result<bool, LimitBlock>, BackendError> {
    let Some(entry) = at.entry else { return Ok(Ok(false)) };
    let value = match &spec.change {
        Change::Value { value, units } => Some(database(*units, *value)),
        Change::Formula(_) | Change::Keep => None,
    };
    if spec.limit.is_none() && value.is_none() {
        return Ok(Ok(false));
    }
    let present = read_limit(reader, entry)?;
    match (&spec.limit, &present) {
        (Some(_), LimitState::Unread) => Ok(Err(LimitBlock::Unreadable)),
        (Some(LimitAsk::Put { limit, .. }), _) if matches!(spec.change, Change::Keep) => {
            check_value(reader, entry, limit).map(|checked| checked.map(|()| false))
        }
        (Some(_), _) => {
            let replaced = !matches!(spec.change, Change::Keep);
            Ok(Ok(replaced && matches!(present, LimitState::Limited(_))))
        }
        (None, LimitState::Limited(limit)) => Ok(match value {
            Some(value) if !limit.holds(value) => {
                Err(LimitBlock::Outside { value, limit: limit.clone() })
            }
            _ => Ok(false),
        }),
        (None, _) => Ok(Ok(false)),
    }
}

/// Remove the entry's old limit before the change; what Solid Edge refused, in words.
pub(super) fn clear_first<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
) -> Result<Option<String>, BackendError> {
    match at.entry {
        Some(entry) => send(reader, (entry, at.name), &LimitAsk::Clear),
        None => Ok(None),
    }
}

/// After the change: put the limit asked, unless the entry's value as read now does not fit
/// it, and read the limit back. `None` when none was asked and the entry is not found again.
/// `cleared_first` says whether the old limit was removed before the change.
pub(super) fn finish<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    (spec, cleared_first): (&VariableSetSpec, bool),
) -> Result<Option<LimitDone>, BackendError> {
    let Some(entry) = translate(reader, at.variables, at.name)? else {
        return Ok(spec.limit.as_ref().map(|_| LimitDone {
            put: Some(LimitPut::NotFound),
            after: LimitState::Unread,
            cleared_first,
        }));
    };
    let done = finish_on(reader, (entry, at.name), (spec, cleared_first));
    reader.release(entry);
    let (put, after) = done?;
    Ok(Some(LimitDone { put, after, cleared_first }))
}

/// Put the limit asked, if any, and read the limit back; a removal is not sent twice.
fn finish_on<A: Automation>(
    reader: &mut Reader<'_, A>,
    (entry, own): (Handle, &str),
    (spec, cleared_first): (&VariableSetSpec, bool),
) -> Result<(Option<LimitPut>, LimitState), BackendError> {
    let put = match &spec.limit {
        Some(LimitAsk::Clear) if cleared_first => Some(LimitPut::Sent { refused: None }),
        Some(ask) => Some(put_checked(reader, (entry, own), ask)?),
        None => None,
    };
    Ok((put, read_limit(reader, entry)?))
}

/// Put `ask` when the entry's value fits the limit asked.
fn put_checked<A: Automation>(
    reader: &mut Reader<'_, A>,
    (entry, own): (Handle, &str),
    ask: &LimitAsk,
) -> Result<LimitPut, BackendError> {
    if let LimitAsk::Put { limit, .. } = ask
        && let Err(block) = check_value(reader, entry, limit)?
    {
        return Ok(LimitPut::NotSent(block));
    }
    let refused = send(reader, (entry, own), ask)?;
    Ok(LimitPut::Sent { refused })
}

/// One entry re-read by name, and what its limit held back: an entry with a limit whose
/// `GetValueOutOfRange` differs from its `Value` by more than [`VALUE_TOLERANCE`].
pub(super) fn read_entry_held<A: Automation>(
    reader: &mut Reader<'_, A>,
    variables: Handle,
    name: &str,
) -> Result<(Option<EntryState>, Option<HeldBack>), BackendError> {
    let Some(entry) = translate(reader, variables, name)? else { return Ok((None, None)) };
    let read = state_held(reader, entry, name);
    reader.release(entry);
    let (state, held) = read?;
    Ok((Some(state), held))
}

/// The entry's state and what its limit held back.
fn state_held<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
    name: &str,
) -> Result<(EntryState, Option<HeldBack>), BackendError> {
    let state = entry_state(reader, entry, name)?;
    let held = held_back(reader, entry, &state)?;
    Ok((state, held))
}

fn held_back<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
    state: &EntryState,
) -> Result<Option<HeldBack>, BackendError> {
    let Some(value) = state.value else { return Ok(None) };
    if !has_limit(reader, entry)?.is_some_and(|(has, _)| has) {
        return Ok(None);
    }
    let what = "Variable.GetValueOutOfRange";
    let refused = match call_value(reader, Target::from(entry), "GetValueOutOfRange", &[], what)? {
        Some(Value::Float(refused)) => refused,
        _ => return Ok(None),
    };
    let held = (refused - value).abs() > VALUE_TOLERANCE;
    let name = state.name.clone();
    Ok(held.then_some(HeldBack { name, value, refused, units: state.units }))
}
