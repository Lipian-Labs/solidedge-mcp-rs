// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variable_set`: add a variable to a registered document or edit one (a variable or a
//! named dimension), after a loop check of our own; then re-read it, what follows it
//! directly, the body volume and the feature statuses.
//!
//! # Members used
//!
//! Document: `Variables` (get). The variables collection: `Query` (method), `Count`, `Item`
//! as `se_variables` reads them, for every entry's name and `Formula`; `Translate(name)`
//! (method, returns the variable or the dimension of that name); `Add(name, formula, units type)` and
//! `Edit(name, formula)` (methods). An entry: `Formula`, `Value`, `UnitsType` (gets).
//! Afterwards `Models` -> `Count`, `Item(1)` and the body's volume (see `volume`), and
//! `DesignEdgebarFeatures` -> `Count`, `Item` -> `Status`, `Name` (gets and methods as
//! `se_features` reads them), and the window is framed. The exposure and the comment of an
//! entry are set in `marks`, its limit in `limits`, after the change or alone; `limits` also
//! checks a value against the entry's limit before it is sent, and tells which of the entries
//! re-read their limit held back.
//!
//! Measured on Solid Edge 2026: `Add("Width", "2 in")` gives the value 0.0508 m and an empty
//! formula; Solid Edge reformats a formula's text (`Width/2` reads back `Width /2`); a refused
//! formula raises an exception with one of the `scode`s of
//! [`FormulaRefusal`](crate::backend::formula::FormulaRefusal) and keeps the old one.

use se_com::automation::{Handle, Target, Value};

use super::get_object;
use super::naming::{Refused, attempt};
use super::registry::Registry;
use super::volume::body_volume;
use crate::backend::BackendError;
use crate::backend::com::properties::{call_value, count, item, text};
use crate::backend::com::variables::{entry_name, query_args};
use crate::backend::com::{Act, Automation, Object, Reader, view};
use crate::backend::features::FeatureStatus;
use crate::backend::formula::{TableEntry, dependents, find_loop, same};
use crate::backend::modeling::Needs;
use crate::backend::variable_set::{
    Change, EntryState, LimitBlock, MAX_DEPENDENTS, MAX_FEATURES_CHECKED, MAX_SCAN, Scan,
    SetAction, SetResult, VariableRefusal, VariableSetDone, VariableSetSpec,
};

mod limits;
mod marks;

/// Where a change goes.
struct Place<'a> {
    doc: Handle,
    variables: Handle,
    /// The existing entry, `None` for a new name.
    entry: Option<Handle>,
    /// The name, as the table spells it when it exists.
    name: &'a str,
    table: &'a [TableEntry],
}

/// Add or edit the variable `spec` names.
pub(in crate::backend::com) fn variable_set<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    spec: &VariableSetSpec,
) -> Result<VariableSetDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Model)?;
    let variables = get_object(reader, doc, "Variables", "PartDocument.Variables")?;
    let (table, scan) = scan_table(reader, variables)?;
    let known = table.iter().find(|e| same(&e.name, &spec.name)).map(|e| e.name.clone());
    let is_known = known.is_some();
    let name = known.unwrap_or_else(|| spec.name.clone());
    // A name beyond a partial scan may exist too: ask for it by name.
    let entry =
        if is_known || scan.partial() { translate(reader, variables, &name)? } else { None };
    let action = if entry.is_some() { SetAction::Edited } else { SetAction::Added };
    let place = Place { doc, variables, entry, name: &name, table: &table };
    let outcome = change(reader, &place, spec)?;
    if let Some(h) = entry {
        reader.release(h);
    }
    reader.release(variables);
    Ok(VariableSetDone { name, action, scan, outcome })
}

/// Check (the exposure and the limit asked for too, before anything is sent), send, and
/// re-read; then set the exposure, comment and limit asked for.
fn change<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<Result<SetResult, VariableRefusal>, BackendError> {
    let keep = matches!(spec.change, Change::Keep);
    if keep && at.entry.is_none() {
        // Nothing was given to add the name with.
        return Ok(Err(VariableRefusal::NotThere));
    }
    let clear_first = match checks(reader, at, spec)? {
        Ok(clear_first) => clear_first,
        Err(refusal) => return Ok(Err(refusal)),
    };
    if keep {
        return keep_value(reader, at, spec).map(Ok);
    }
    let before = body_volume(reader, at.doc)?;
    if clear_first && let Some(why) = limits::clear_first(reader, at)? {
        return Ok(Err(VariableRefusal::Limit(LimitBlock::NotCleared(why))));
    }
    if let Err(refusal) = send(reader, at, spec)? {
        return Ok(Err(refusal));
    }
    view::frame(reader, at.doc)?;
    let mut result = after(reader, at)?;
    result.volume_before = before.volume;
    result.volume_accuracy = result.volume_accuracy.with(before.accuracy);
    result.marks = marks::set(reader, at, &spec.marks)?;
    result.limit = limits::finish(reader, at, (spec, clear_first))?;
    Ok(Ok(result))
}

/// Every check before anything is sent: ours on the formula, value and units, the exposure,
/// and the limit. Whether the entry's old limit is to be removed before the change.
fn checks<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<Result<bool, VariableRefusal>, BackendError> {
    if let Some(refusal) = precheck(reader, at, spec)? {
        return Ok(Err(refusal));
    }
    if let Some(block) = marks::preflight(reader, at, &spec.marks)? {
        return Ok(Err(VariableRefusal::Exposure(block)));
    }
    Ok(limits::preflight(reader, at, spec)?.map_err(VariableRefusal::Limit))
}

/// `Variables.Add` or `Variables.Edit`; Solid Edge's refusal of the formula as `Err`.
fn send<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<Result<(), VariableRefusal>, BackendError> {
    let (member, what) = match at.entry {
        Some(_) => ("Edit", "Variables.Edit"),
        None => ("Add", "Variables.Add"),
    };
    let mut args = vec![Value::Str(at.name.to_owned()), Value::Str(spec.change.text())];
    if at.entry.is_none() {
        args.push(Value::Int(spec.new_units_type()));
    }
    match attempt(reader, Act::Call, at.variables.into(), (member, &args), what)? {
        Ok(Value::Object(h)) => reader.release(h),
        Ok(_) => {}
        Err(Refused::Known(code)) => return Ok(Err(VariableRefusal::SolidEdge(code))),
        Err(Refused::Other(cause)) => return Err(BackendError::Failed { cause }),
    }
    Ok(Ok(()))
}

/// Set only the exposure, comment and limit of an existing entry; `checks` ran before.
fn keep_value<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<SetResult, BackendError> {
    let marks = marks::set(reader, at, &spec.marks)?;
    let limit = limits::finish(reader, at, (spec, false))?;
    let entry = read_entry(reader, at.variables, at.name)?;
    Ok(SetResult { entry, marks, limit, ..SetResult::default() })
}

/// Our own refusals: a loop the formula would close; a value for an entry with a formula
/// (Solid Edge would accept it and change nothing); units that do not suit an existing entry.
fn precheck<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<Option<VariableRefusal>, BackendError> {
    if let Change::Formula(f) = &spec.change
        && let Some(path) = find_loop(at.name, f, at.table)
    {
        return Ok(Some(VariableRefusal::Loop(path)));
    }
    let (Some(entry), Some(units)) = (at.entry, spec.units) else { return Ok(None) };
    let t = Target::from(entry);
    if matches!(spec.change, Change::Value { .. }) {
        let formula = reader.string(t, "Formula", "Variable.Formula")?;
        if let Some(formula) = formula.filter(|f| !f.trim().is_empty()) {
            return Ok(Some(VariableRefusal::HasFormula(formula)));
        }
    }
    let kind = reader.integer(t, "UnitsType", "Variable.UnitsType")?;
    Ok(kind.filter(|k| !units.fits(*k)).map(VariableRefusal::Units))
}

/// The entry, its direct dependents and what their limits held back, the body and the
/// feature statuses after the change.
fn after<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
) -> Result<SetResult, BackendError> {
    let (entry, held) = limits::read_entry_held(reader, at.variables, at.name)?;
    let names = dependents(at.name, at.table);
    let mut result = SetResult {
        entry,
        held: held.into_iter().collect(),
        more_dependents: names.len().saturating_sub(MAX_DEPENDENTS),
        ..SetResult::default()
    };
    for name in names.iter().take(MAX_DEPENDENTS) {
        let (state, held) = limits::read_entry_held(reader, at.variables, name)?;
        result.dependents.extend(state);
        result.held.extend(held);
    }
    let after = body_volume(reader, at.doc)?;
    (result.volume_after, result.volume_accuracy) = (after.volume, after.accuracy);
    (result.failed, result.features_read) = failed_features(reader, at.doc)?;
    Ok(result)
}

/// Every entry's name and formula, at most [`MAX_SCAN`]; through the table's query (variables
/// and dimensions), else the collection itself (variables only).
pub(super) fn scan_table<A: Automation>(
    reader: &mut Reader<'_, A>,
    variables: Handle,
) -> Result<(Vec<TableEntry>, Scan), BackendError> {
    let query = call_value(reader, variables.into(), "Query", &query_args(), "Variables.Query")?;
    let (list, dimensions) = match query {
        Some(Value::Object(list)) => (list, true),
        _ => (variables, false),
    };
    let total = count(reader, list, "Variables.Count")?;
    let mut table = Vec::new();
    for position in 0..total.unwrap_or(0).min(MAX_SCAN) {
        let Some(var) = item(reader, list, position, "Variables.Item")? else { continue };
        let name = entry_name(reader, var)?;
        let formula = reader.string(var.into(), "Formula", "Variable.Formula")?;
        reader.release(var);
        if let Some(name) = name {
            table.push(TableEntry { name: name.text, formula: formula.unwrap_or_default() });
        }
    }
    if dimensions {
        reader.release(list);
    }
    let scan = Scan { read: table.len(), total, dimensions };
    Ok((table, scan))
}

/// The entry of that name (`Variables.Translate`), `None` when not answered with an object.
fn translate<A: Automation>(
    reader: &mut Reader<'_, A>,
    variables: Handle,
    name: &str,
) -> Result<Option<Handle>, BackendError> {
    let args = [Value::Str(name.to_owned())];
    Ok(call_value(reader, variables.into(), "Translate", &args, "Variables.Translate")?
        .and_then(|v| v.as_handle()))
}

/// One entry re-read by name.
pub(super) fn read_entry<A: Automation>(
    reader: &mut Reader<'_, A>,
    variables: Handle,
    name: &str,
) -> Result<Option<EntryState>, BackendError> {
    let Some(entry) = translate(reader, variables, name)? else { return Ok(None) };
    let state = entry_state(reader, entry, name);
    reader.release(entry);
    state.map(Some)
}

/// An entry's value, formula and units type; `name` is its name.
fn entry_state<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
    name: &str,
) -> Result<EntryState, BackendError> {
    let t = Target::from(entry);
    let value = reader.float(t, "Value", "Variable.Value")?;
    let formula = reader.string(t, "Formula", "Variable.Formula")?;
    let units = reader.integer(t, "UnitsType", "Variable.UnitsType")?;
    Ok(EntryState { name: name.to_owned(), value, formula, units })
}

/// The names of the features whose status is failed (at most [`MAX_FEATURES_CHECKED`] are
/// checked), and whether the feature list was read.
fn failed_features<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<(Vec<String>, bool), BackendError> {
    let (found, read) = features_where(reader, doc, |status| status == FeatureStatus::Failed)?;
    Ok((found.into_iter().map(|(name, _)| name).collect(), read))
}

/// The names and statuses of the features of the ordered feature list whose status is
/// `wanted` (at most [`MAX_FEATURES_CHECKED`] are checked), and whether the whole list was
/// read: false when it did not answer its count or holds more than are checked. An
/// entry that answers no status (a sketch, a reference plane) is passed over.
pub(super) fn features_where<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    wanted: fn(FeatureStatus) -> bool,
) -> Result<(Vec<(String, FeatureStatus)>, bool), BackendError> {
    let what = "Document.DesignEdgebarFeatures";
    let Object::Some(features) = reader.object(doc.into(), "DesignEdgebarFeatures", what)? else {
        return Ok((Vec::new(), false));
    };
    let total = count(reader, features, "EdgebarFeatures.Count")?;
    let mut found = Vec::new();
    for position in 0..total.unwrap_or(0).min(MAX_FEATURES_CHECKED) {
        let Some(feature) = item(reader, features, position, "EdgebarFeatures.Item")? else {
            continue;
        };
        let t = Target::from(feature);
        let status = reader.integer(t, "Status", "Feature.Status")?.map(FeatureStatus::from_raw);
        if let Some(status) = status.filter(|s| wanted(*s)) {
            let name = text(reader, t, "Name", "Feature.Name")?.map(|n| n.text);
            let name = name.unwrap_or_else(|| format!("entry {}", position.saturating_add(1)));
            found.push((name, status));
        }
        reader.release(feature);
    }
    reader.release(features);
    Ok((found, total.is_some_and(|t| t <= MAX_FEATURES_CHECKED)))
}
