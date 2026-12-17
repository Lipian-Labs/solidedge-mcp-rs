// SPDX-License-Identifier: MIT OR Apache-2.0
//! Changes Solid Edge may refuse for a reason the caller can fix (a name or a formula), with
//! the refusal kept apart from the errors that end a call; and naming a sketch dimension.
//!
//! # Members used
//!
//! Dimension: `VariableTableName` and `Formula` (read-write properties, put), `Value` (read).
//! Measured on Solid Edge 2026: a driving dimension stays driving when named and given a
//! formula; a refused name or formula raises an exception with one of the `scode`s of
//! [`FormulaRefusal`] and no description, and leaves the old one.

use se_com::automation::{AutomationError, Handle, Target, Value};

use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader, degrades, fatal};
use crate::backend::formula::FormulaRefusal;
use crate::backend::variable_set::{DimensionName, NameDone, Named};

/// Why Solid Edge refused one change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refused {
    /// One of the four codes with a known meaning.
    Known(FormulaRefusal),
    /// Any other refusal of this one member, in words.
    Other(String),
}

impl Refused {
    /// The refusal in words, for `name`.
    pub(super) fn words(&self, name: &str) -> String {
        match self {
            Self::Known(code) => code.words(name),
            Self::Other(text) => text.clone(),
        }
    }
}

/// A get, call or put whose objects are recorded, as [`Reader::act`], except that a refusal of
/// this one member is `Ok(Err(..))`; only errors about the connection are `Err`.
pub(super) fn attempt<A: Automation>(
    reader: &mut Reader<'_, A>,
    how: Act,
    target: Target,
    call: (&str, &[Value]),
    what: &str,
) -> Result<Result<Value, Refused>, BackendError> {
    let (member, args) = call;
    reader.reads = reader.reads.saturating_add(1);
    let answer = match how {
        Act::Get => reader.auto.get(target, member, args),
        Act::Call => reader.auto.call(target, member, args),
        Act::Put => {
            let value = args.first().cloned().unwrap_or(Value::Empty);
            reader.auto.put(target, member, value).map(|()| Value::Empty)
        }
    };
    let error = match answer {
        Ok(value) => {
            reader.track(&value);
            return Ok(Ok(value));
        }
        Err(e) => e,
    };
    if let AutomationError::Exception { scode, .. } = &error
        && let Some(code) = FormulaRefusal::from_scode(*scode)
    {
        return Ok(Err(Refused::Known(code)));
    }
    if degrades(&error) {
        return Ok(Err(Refused::Other(format!("{what} failed: {error}"))));
    }
    Err(fatal(error, what))
}

/// Name the driving dimension `dim` (not released here) as `name` asks, then give it the
/// formula, then re-read its value. `drawn` is its value before.
pub(super) fn name_dimension<A: Automation>(
    reader: &mut Reader<'_, A>,
    dim: Handle,
    name: &DimensionName,
    drawn: Option<f64>,
) -> Result<NameDone, BackendError> {
    let t = Target::from(dim);
    let mut done = NameDone {
        label: name.label(),
        name: name.name.clone(),
        formula: name.formula.clone(),
        outcome: Err(String::new()),
    };
    let text = [Value::Str(name.name.clone())];
    let what = "Dimension.VariableTableName (put)";
    if let Err(refused) = attempt(reader, Act::Put, t, ("VariableTableName", &text), what)? {
        done.outcome = Err(format!("the name was refused: {}", refused.words(&name.name)));
        return Ok(done);
    }
    let mut formula_refused = None;
    if let Some(formula) = &name.formula {
        let text = [Value::Str(formula.trim().to_owned())];
        let what = "Dimension.Formula (put)";
        if let Err(refused) = attempt(reader, Act::Put, t, ("Formula", &text), what)? {
            formula_refused = Some(refused.words(&name.name));
        }
    }
    let value = reader.float(t, "Value", "Dimension.Value")?;
    done.outcome = Ok(Named { drawn, value, formula_refused });
    Ok(done)
}
