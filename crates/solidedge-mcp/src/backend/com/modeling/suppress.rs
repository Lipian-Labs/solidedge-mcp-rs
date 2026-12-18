// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_feature_suppress`: suppress a feature of a registered part or bring it back, by hand or
//! with a formula, through the feature's suppress variable; then re-read the feature, the
//! variable, what its formula uses, the body volume and the feature statuses.
//!
//! # Members used
//!
//! Document: `Models` (get) -> `Count`, `Item(1)` (method) -> `Features` (get) -> `Count`,
//! `Item(index)` (method, 1-based). A feature: `Name`, `Suppress`, `Status` and
//! `SuppressVariable` (gets). The suppress variable: `DisplayName`, `Name`, `Value`,
//! `Formula`, `UnitsType` (gets); `Value`, `Formula` and `VariableTableName` (puts). The
//! variable table is read as `se_variable_set` reads it, and afterwards the body volume, the
//! ordered feature list's statuses and the window framing are those of `variable`.
//!
//! Measured on Solid Edge 2026:
//!
//! - `SuppressVariable` creates the variable when the feature had none, named
//!   `<FeatureName>_Suppress`, value 0, no formula, units type 58. It is an ordinary entry of
//!   the variable table from then on. So a call that is refused afterwards may still have
//!   added that entry; it changes nothing in the model.
//! - `Value` put 1 suppresses the feature at once and 0 brings it back; other numbers are
//!   rounded, so only those two are sent.
//! - `Value` put on a variable that has a formula succeeds and silently removes the formula,
//!   so a state by hand is refused here before anything is put. `Feature.Suppress` put removes
//!   the formula too and is never used.
//! - `Formula` put takes a name or an expression (read back respaced) and the feature then
//!   follows it. An empty `formula` is sent as a `Value` put of the value the variable has,
//!   which removes the formula and keeps the state. A
//!   refused formula raises one of the `scode`s of
//!   [`FormulaRefusal`](crate::backend::formula::FormulaRefusal).
//! - `VariableTableName` put renames the variable.
//! - With the base feature suppressed there is no body and `Body.Volume` fails; the volume is
//!   then unknown (`None`), not an error. The volume is read as `volume` reads it.

use se_com::automation::{Handle, Target, Value};

use super::get_object;
use super::naming::{Refused, attempt};
use super::registry::Registry;
use super::variable::{features_where, read_entry, scan_table};
use super::volume::body_volume;
use crate::backend::BackendError;
use crate::backend::com::properties::{count, item};
use crate::backend::com::variables::entry_name;
use crate::backend::com::{Act, Automation, Reader, view};
use crate::backend::features::FeatureStatus;
use crate::backend::formula::{TableEntry, find_loop, names_used, same};
use crate::backend::modeling::Needs;
use crate::backend::modeling::suppress::{
    FeatureState, SuppressChange, SuppressDone, SuppressRefusal, SuppressResult, SuppressSpec,
    Troubled, in_trouble,
};
use crate::backend::variable_set::{EntryState, MAX_DEPENDENTS, MAX_FEATURES_CHECKED};

/// Where a change goes.
struct Site<'a> {
    doc: Handle,
    /// The feature, from the first model's feature collection.
    feature: Handle,
    /// Its suppress variable.
    variable: Handle,
    /// The document's variable table.
    variables: Handle,
    /// The suppress variable's name before the call.
    name: &'a str,
    table: &'a [TableEntry],
    /// Whether the table was read only in part, so a name's absence from it proves nothing.
    partial: bool,
}

/// Suppress the feature `spec` names, bring it back, or give its suppress variable a formula.
pub(in crate::backend::com) fn feature_suppress<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    spec: &SuppressSpec,
) -> Result<SuppressDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let (feature, feature_name) = find_feature(reader, doc, spec)?;
    let before = feature_state(reader, feature)?;
    let variable = get_object(reader, feature, "SuppressVariable", "Feature.SuppressVariable")?;
    let name = entry_name(reader, variable)?.map(|n| n.text).filter(|n| !n.is_empty());
    let Some(name) = name else {
        return Err(BackendError::Failed {
            cause: format!(
                "the suppress variable of {feature_name} did not answer its name, so nothing \
                 was changed"
            ),
        });
    };
    let variables = get_object(reader, doc, "Variables", "PartDocument.Variables")?;
    let (table, scan) = scan_table(reader, variables)?;
    let partial = scan.partial();
    let site = Site { doc, feature, variable, variables, name: &name, table: &table, partial };
    let outcome = change(reader, &site, spec)?;
    for handle in [variables, variable, feature] {
        reader.release(handle);
    }
    Ok(SuppressDone { feature: feature_name, variable: name, before, scan, outcome })
}

/// The feature of the first model whose name is the one asked for (whole, ignoring case; at
/// most [`MAX_FEATURES_CHECKED`] are looked at), with its name as the model spells it.
fn find_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    spec: &SuppressSpec,
) -> Result<(Handle, String), BackendError> {
    let models = get_object(reader, doc, "Models", "PartDocument.Models")?;
    let has_model = count(reader, models, "Models.Count")?.is_some_and(|n| n > 0);
    let model = if has_model { item(reader, models, 0, "Models.Item")? } else { None };
    reader.release(models);
    let Some(model) = model else {
        return Err(not_found(spec, "the part has no feature yet"));
    };
    let features = get_object(reader, model, "Features", "Model.Features")?;
    reader.release(model);
    let total = count(reader, features, "Features.Count")?.unwrap_or(0);
    let mut found = None;
    for position in 0..total.min(MAX_FEATURES_CHECKED) {
        let Some(feature) = item(reader, features, position, "Features.Item")? else { continue };
        let name = reader.string(feature.into(), "Name", "Feature.Name")?;
        if let Some(name) = name.filter(|n| same(n, &spec.feature)) {
            found = Some((feature, name));
            break;
        }
        reader.release(feature);
    }
    reader.release(features);
    found.ok_or_else(|| not_found(spec, &format!("its model has {total} feature(s)")))
}

/// No feature of that name; `why` says what was found instead.
fn not_found(spec: &SuppressSpec, why: &str) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "a feature named {} in {} ({why}); se_features lists the names",
            spec.feature, spec.document
        ),
    }
}

/// A feature's suppress flag and status.
fn feature_state<A: Automation>(
    reader: &mut Reader<'_, A>,
    feature: Handle,
) -> Result<FeatureState, BackendError> {
    let t = Target::from(feature);
    let suppressed = reader.boolean(t, "Suppress", "Feature.Suppress")?;
    let status = reader.integer(t, "Status", "Feature.Status")?.map(FeatureStatus::from_raw);
    Ok(FeatureState { suppressed, status })
}

/// Check, put, rename, and re-read.
fn change<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Site<'_>,
    spec: &SuppressSpec,
) -> Result<Result<SuppressResult, SuppressRefusal>, BackendError> {
    if let Some(refusal) = precheck(reader, at, spec)? {
        return Ok(Err(refusal));
    }
    let before = body_volume(reader, at.doc)?;
    let (member, value, what) = match &spec.change {
        SuppressChange::State(suppressed) => {
            let value = Value::Float(SuppressChange::state_value(*suppressed));
            ("Value", value, "SuppressVariable.Value (put)")
        }
        SuppressChange::Formula(f) => {
            ("Formula", Value::Str(f.clone()), "SuppressVariable.Formula (put)")
        }
        SuppressChange::ClearFormula => {
            ("Value", Value::Float(present_value(reader, at)?), "SuppressVariable.Value (put)")
        }
    };
    match attempt(reader, Act::Put, at.variable.into(), (member, &[value]), what)? {
        Ok(_) => {}
        Err(Refused::Known(code)) => return Ok(Err(SuppressRefusal::SolidEdge(code))),
        Err(Refused::Other(cause)) => return Err(BackendError::Failed { cause }),
    }
    let rename_refused = rename(reader, at, spec)?;
    view::frame(reader, at.doc)?;
    let mut result = after(reader, at)?;
    result.volume_before = before.volume;
    result.volume_accuracy = result.volume_accuracy.with(before.accuracy);
    result.rename_refused = rename_refused;
    Ok(Ok(result))
}

/// A suppress variable's value at or above this reads as suppressed: Solid Edge keeps only
/// 0 or 1, so the midpoint tells the two apart without comparing floats for equality.
const SUPPRESSED_FROM: f64 = 0.5;

/// The suppress variable's value now, as the 1.0 or 0.0 to put back. Putting the value a
/// variable already has is how its formula is removed: Solid Edge drops the formula and keeps
/// the state, while an empty `Formula` put was refused (0x80004005) when sent from here.
fn present_value<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Site<'_>,
) -> Result<f64, BackendError> {
    let value = reader.float(at.variable.into(), "Value", "SuppressVariable.Value")?;
    value.map(|v| SuppressChange::state_value(v >= SUPPRESSED_FROM)).ok_or_else(|| {
        BackendError::Failed {
            cause: format!(
                "{} did not answer its value, so its formula was left as it is",
                at.name
            ),
        }
    })
}

/// Our own refusals, before anything is put: a new name another entry has, or may have
/// because the table was read only in part; a state by hand
/// for a variable with a formula (Solid Edge would take it and remove the formula); a loop
/// the formula would close.
fn precheck<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Site<'_>,
    spec: &SuppressSpec,
) -> Result<Option<SuppressRefusal>, BackendError> {
    if let Some(new) = spec.rename.as_deref().filter(|new| !same(new, at.name)) {
        if let Some(taken) = at.table.iter().find(|e| same(&e.name, new)) {
            return Ok(Some(SuppressRefusal::NameTaken(taken.name.clone())));
        }
        if at.partial {
            return Ok(Some(SuppressRefusal::NameUnchecked(new.to_owned())));
        }
    }
    match &spec.change {
        SuppressChange::State(_) => {
            let what = "SuppressVariable.Formula";
            let Some(formula) = reader.string(at.variable.into(), "Formula", what)? else {
                return Err(BackendError::Failed {
                    cause: format!(
                        "{} did not answer whether it has a formula; a state set by hand would \
                         remove one unseen, so nothing was changed",
                        at.name
                    ),
                });
            };
            let has_formula = !formula.trim().is_empty();
            Ok(has_formula.then_some(SuppressRefusal::HasFormula(formula)))
        }
        SuppressChange::Formula(f) => {
            Ok(find_loop(at.name, f, at.table).map(SuppressRefusal::Loop))
        }
        SuppressChange::ClearFormula => Ok(None),
    }
}

/// Give the suppress variable the name asked for, when it is another than it has. Why Solid
/// Edge refused it, when it did: the change made before stays.
fn rename<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Site<'_>,
    spec: &SuppressSpec,
) -> Result<Option<String>, BackendError> {
    let Some(new) = spec.rename.as_deref().filter(|new| *new != at.name) else {
        return Ok(None);
    };
    let args = [Value::Str(new.to_owned())];
    let what = "SuppressVariable.VariableTableName (put)";
    let put = attempt(reader, Act::Put, at.variable.into(), ("VariableTableName", &args), what)?;
    Ok(put.err().map(|refused| refused.words(new)))
}

/// The feature, its suppress variable, the entries the variable's formula uses, the body and
/// the feature statuses after the change.
fn after<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Site<'_>,
) -> Result<SuppressResult, BackendError> {
    let variable = variable_state(reader, at.variable, at.name)?;
    let used = names_used(variable.formula.as_deref().unwrap_or_default());
    let mut result = SuppressResult {
        after: feature_state(reader, at.feature)?,
        more_uses: used.len().saturating_sub(MAX_DEPENDENTS),
        ..SuppressResult::default()
    };
    for name in used.iter().take(MAX_DEPENDENTS) {
        // A word that is no entry of the table (a unit, say) is passed over.
        if let Some(state) = read_entry(reader, at.variables, name)? {
            result.uses.push(state);
        }
    }
    result.variable = Some(variable);
    let after = body_volume(reader, at.doc)?;
    (result.volume_after, result.volume_accuracy) = (after.volume, after.accuracy);
    let (found, read) = features_where(reader, at.doc, in_trouble)?;
    result.troubled = found.into_iter().map(|(name, status)| Troubled { name, status }).collect();
    result.features_read = read;
    Ok(result)
}

/// The suppress variable as it reads now; `old` stands in for a name it does not answer.
fn variable_state<A: Automation>(
    reader: &mut Reader<'_, A>,
    variable: Handle,
    old: &str,
) -> Result<EntryState, BackendError> {
    let t = Target::from(variable);
    let name = entry_name(reader, variable)?.map(|n| n.text).filter(|n| !n.is_empty());
    let value = reader.float(t, "Value", "SuppressVariable.Value")?;
    let formula = reader.string(t, "Formula", "SuppressVariable.Formula")?;
    let units = reader.integer(t, "UnitsType", "SuppressVariable.UnitsType")?;
    Ok(EntryState { name: name.unwrap_or_else(|| old.to_owned()), value, formula, units })
}
