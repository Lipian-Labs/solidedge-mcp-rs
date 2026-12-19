// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM reader of `se_variables`.
//!
//! # Members used
//!
//! All checked as read-only in the API index built from the installed type libraries.
//! Document: `Variables` (get). The variables collection: `Query(criterion, named by, type,
//! case-insensitive)`, a METHOD that returns a new list object and changes nothing, called
//! with `"*"`, 2 (user and system names), 3 (dimensions and variables) and `true`; when it is
//! not answered, the collection's own `Count` and `Item(index)` (variables only). The list:
//! `Count` (get) and `Item(index)` (method, 1-based). An entry: `Type`, `DisplayName`, `Name`,
//! `Value`, `UnitsType`, `Formula`, `Expose`, and `ExposeName` only when exposed (gets).
//!
//! Measured on Solid Edge 2026: the collection also holds unnamed internal variables that the
//! query leaves out, so the query is what the variable table shows.

use se_com::automation::{Handle, Target, Value};

use super::document::checked_document;
use super::properties::{call_value, count, field, item, text};
use super::{Automation, Object, Reader};
use crate::backend::BackendError;
use crate::backend::DocumentRef;
use crate::backend::properties::{DocumentRead, Text};
use crate::backend::variables::{
    FilterScan, MAX_FILTER_SCAN, VariableInfo, VariableKind, VariableQuery, VariableSource,
    VariableTable, reads_variables,
};

/// `Query`'s arguments: every name, by user and system name, dimensions and variables,
/// ignoring case.
pub(super) fn query_args() -> [Value; 4] {
    [Value::Str("*".to_owned()), Value::Int(2), Value::Int(3), Value::Bool(true)]
}

/// An entry's name: its display name, else its name.
pub(super) fn entry_name<A: Automation>(
    reader: &mut Reader<'_, A>,
    var: Handle,
) -> Result<Option<Text>, BackendError> {
    match text(reader, var.into(), "DisplayName", "Variable.DisplayName")? {
        Some(name) if !name.text.is_empty() => Ok(Some(name)),
        display => Ok(text(reader, var.into(), "Name", "Variable.Name")?.or(display)),
    }
}

/// Whether an entry is exposed as a custom property (`Expose`, a number or a boolean); `None`
/// when not answered.
pub(super) fn exposed<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Target,
) -> Result<Option<bool>, BackendError> {
    Ok(match reader.value(target, "Expose", &[], "Variable.Expose")? {
        Some(Value::Int(n)) => Some(n != 0),
        Some(Value::Bool(b)) => Some(b),
        _ => None,
    })
}

/// One entry; `name` when it was read already.
fn entry<A: Automation>(
    reader: &mut Reader<'_, A>,
    var: Handle,
    position: usize,
    name: Option<Option<Text>>,
) -> Result<VariableInfo, BackendError> {
    let target = Target::from(var);
    let kind = reader.integer(target, "Type", "Variable.Type")?.map(VariableKind::from_raw);
    let name = match name {
        Some(name) => name,
        None => entry_name(reader, var)?,
    };
    let value = field(reader, target, "Value", "Variable.Value")?;
    let units = reader.integer(target, "UnitsType", "Variable.UnitsType")?;
    let formula = text(reader, target, "Formula", "Variable.Formula")?;
    let exposed = exposed(reader, target)?;
    let expose_name = if exposed == Some(true) {
        text(reader, target, "ExposeName", "Variable.ExposeName")?
    } else {
        None
    };
    Ok(VariableInfo { position, kind, name, value, units, formula, exposed, expose_name })
}

pub(super) fn read_variables<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    query: &VariableQuery,
) -> Result<DocumentRead<VariableTable>, BackendError> {
    let Some(doc) = checked_document(reader, target)? else {
        return Ok(DocumentRead::NoActiveDocument);
    };
    let document = doc.header;
    if !reads_variables(document.kind) {
        reader.release(doc.handle);
        return Ok(DocumentRead::WrongKind { document });
    }
    let variables = reader.object(doc.handle.into(), "Variables", "Document.Variables")?;
    reader.release(doc.handle);
    let Object::Some(variables) = variables else {
        return Err(BackendError::Unsupported {
            what: "the document's variable table (Variables)".to_owned(),
        });
    };
    let (list, source) =
        match call_value(reader, variables.into(), "Query", &query_args(), "Variables.Query")? {
            Some(Value::Object(list)) => {
                reader.release(variables);
                (list, VariableSource::Query)
            }
            _ => (variables, VariableSource::Collection),
        };
    let total = count(reader, list, "Variables.Count")?.ok_or_else(|| {
        BackendError::Unsupported { what: "the number of variables (Count)".to_owned() }
    })?;
    let mut table = VariableTable {
        source,
        total,
        offset: query.offset,
        entries: Vec::new(),
        end: query.offset,
        unreadable: 0,
        filter: None,
    };
    match query.filter.as_deref() {
        None => {
            let start = query.offset.min(total);
            let end = start.saturating_add(query.limit).min(total);
            for position in start..end {
                match item(reader, list, position, "Variables.Item")? {
                    Some(var) => {
                        let info = entry(reader, var, position, None)?;
                        reader.release(var);
                        table.entries.push(info);
                    }
                    None => table.unreadable = table.unreadable.saturating_add(1),
                }
            }
            table.end = end.max(query.offset);
        }
        Some(filter) => {
            let wanted = filter.to_lowercase();
            let end = query.offset.saturating_add(query.limit);
            let mut scan = FilterScan { scanned: 0, matched: 0 };
            for position in 0..total.min(MAX_FILTER_SCAN) {
                scan.scanned = scan.scanned.saturating_add(1);
                let Some(var) = item(reader, list, position, "Variables.Item")? else {
                    table.unreadable = table.unreadable.saturating_add(1);
                    continue;
                };
                let name = entry_name(reader, var)?;
                if name.is_none() {
                    // Without a name it cannot be matched: as good as unreadable here.
                    table.unreadable = table.unreadable.saturating_add(1);
                }
                if name.as_ref().is_some_and(|n| n.text.to_lowercase().contains(&wanted)) {
                    if (query.offset..end).contains(&scan.matched) {
                        let info = entry(reader, var, position, Some(name))?;
                        table.entries.push(info);
                    }
                    scan.matched = scan.matched.saturating_add(1);
                }
                reader.release(var);
            }
            table.end = scan.matched.min(end).max(query.offset);
            table.filter = Some(scan);
        }
    }
    reader.release(list);
    Ok(DocumentRead::Read { document, data: table })
}
