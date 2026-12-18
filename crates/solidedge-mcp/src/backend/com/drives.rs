// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM reader of `se_drives`: the variable tables of every open document (the asked one
//! first), and the top-level occurrences of assemblies whose formulas link to other files.
//!
//! # Members used
//!
//! All read-only. The document check's members (see `document.rs`) for the asked document.
//! Application: `Documents`; Documents: `Count`, `Item(index)`. Document: `Name`, `FullName`,
//! `Path`, `Type`, `Variables`, and for an assembly `Occurrences`. The variable table as
//! `se_variables` reads it (`Query`, else the collection's own `Count` and `Item`). An entry:
//! `DisplayName` (then `Name` when empty), `SystemName`, `Formula`, `Value`, `UnitsType`
//! (gets). Occurrences: `Count` and `Item(index)` (a method); an occurrence:
//! `OccurrenceFileName`. Nothing is opened, activated, put or saved.
//!
//! # Caps
//!
//! At most [`DrivesOptions::max_documents`] documents, [`DrivesOptions::max_entries`]
//! entries per document and [`DrivesOptions::max_children`] occurrences per assembly; the
//! read stops at the next entry once [`DrivesOptions::time_limit`] has passed. A document
//! that goes away while it is read is marked so and the read goes on with the next one.

use std::time::Duration;

use se_com::automation::{Handle, Target, Value};

use super::document::checked_document;
use super::properties::{call_value, count, item, text};
use super::variables::{entry_name, query_args};
use super::{Automation, Object, Reader};
use crate::backend::drives::link::has_link;
use crate::backend::drives::{
    Children, DriveDocument, DriveEntry, DriveStats, DrivesOptions, DrivesRead, Stop, TableState,
};
use crate::backend::variables::{VariableSource, reads_variables};
use crate::backend::{BackendError, DocumentRef};
use crate::live::same_file_name;

/// The clock and caps of one read.
struct Budget<'c> {
    clock: &'c dyn Fn() -> Duration,
    started: Duration,
    options: DrivesOptions,
}

impl Budget<'_> {
    fn out_of_time(&self) -> bool {
        (self.clock)().saturating_sub(self.started) >= self.options.time_limit
    }
}

/// One entry, and whether all of its name, system name and formula were read whole (an
/// empty formula that was answered counts as read).
fn read_entry<A: Automation>(
    reader: &mut Reader<'_, A>,
    var: Handle,
) -> Result<(DriveEntry, bool), BackendError> {
    let t = Target::from(var);
    let name = entry_name(reader, var)?;
    let system_name = reader.string(t, "SystemName", "Variable.SystemName")?;
    let formula = text(reader, t, "Formula", "Variable.Formula")?;
    let whole = system_name.is_some()
        && [&name, &formula].into_iter().all(|t| t.as_ref().is_some_and(|t| !t.is_cut()));
    let value = reader.float(t, "Value", "Variable.Value")?;
    let units = reader.integer(t, "UnitsType", "Variable.UnitsType")?;
    let (name, formula) = (name.map(|n| n.text), formula.map(|f| f.text));
    Ok((DriveEntry { name, system_name, formula, value, units }, whole))
}

/// The table's list (the query's answer, else the collection) and where it came from.
fn table_list<A: Automation>(
    reader: &mut Reader<'_, A>,
    variables: Handle,
) -> Result<(Handle, VariableSource), BackendError> {
    match call_value(reader, variables.into(), "Query", &query_args(), "Variables.Query")? {
        Some(Value::Object(list)) => {
            reader.release(variables);
            Ok((list, VariableSource::Query))
        }
        _ => Ok((variables, VariableSource::Collection)),
    }
}

/// The entries of `doc`'s table into `out`.
fn read_table<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    out: &mut DriveDocument,
    budget: &Budget<'_>,
) -> Result<(), BackendError> {
    let Object::Some(variables) = reader.object(doc.into(), "Variables", "Document.Variables")?
    else {
        out.state = TableState::Unreadable;
        return Ok(());
    };
    let (list, source) = table_list(reader, variables)?;
    out.source = source;
    let Some(total) = count(reader, list, "Variables.Count")? else {
        reader.release(list);
        out.state = TableState::Unreadable;
        return Ok(());
    };
    out.total = total;
    for position in 0..total {
        if position >= budget.options.max_entries {
            out.cut = Some(Stop::Cap);
            break;
        }
        if budget.out_of_time() {
            out.cut = Some(Stop::Time);
            break;
        }
        match item(reader, list, position, "Variables.Item")? {
            Some(var) => {
                let entry = read_entry(reader, var);
                reader.release(var);
                let (entry, whole) = entry?;
                if !whole {
                    out.doubtful = out.doubtful.saturating_add(1);
                }
                out.entries.push(entry);
            }
            None => out.unreadable = out.unreadable.saturating_add(1),
        }
    }
    reader.release(list);
    Ok(())
}

/// The top-level occurrences' files of the assembly `doc`.
fn read_children<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    budget: &Budget<'_>,
) -> Result<Option<Children>, BackendError> {
    let what = "AssemblyDocument.Occurrences";
    let Object::Some(occurrences) = reader.object(doc.into(), "Occurrences", what)? else {
        return Ok(None);
    };
    let Some(total) = count(reader, occurrences, "Occurrences.Count")? else {
        reader.release(occurrences);
        return Ok(None);
    };
    let mut children = Children { files: Vec::new(), total };
    for position in 0..total.min(budget.options.max_children) {
        if budget.out_of_time() {
            break;
        }
        let Some(node) = item(reader, occurrences, position, "Occurrences.Item")? else {
            continue;
        };
        let file = reader.string(node.into(), "OccurrenceFileName", "Occurrence.FileName")?;
        reader.release(node);
        children.files.extend(file);
    }
    reader.release(occurrences);
    Ok(Some(children))
}

/// Everything of one document: identity, kind, table, and children when needed.
fn read_document<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    out: &mut DriveDocument,
    budget: &Budget<'_>,
) -> Result<(), BackendError> {
    let (name, full) = reader.identity(doc, "Document")?;
    out.name = name;
    out.full_path = full;
    out.kind = reader
        .integer(doc.into(), "Type", "Document.Type")?
        .map(crate::backend::DocumentKind::from_raw);
    if !reads_variables(out.kind) {
        out.state = TableState::NoTable;
        return Ok(());
    }
    read_table(reader, doc, out, budget)?;
    let linked = out.entries.iter().any(|e| e.formula.as_deref().is_some_and(has_link));
    if out.is_assembly() && linked && !budget.out_of_time() {
        out.children = read_children(reader, doc, budget)?;
    }
    Ok(())
}

/// [`read_document`], with a document that went away marked so instead of failing the call.
/// The handle is released.
fn read_or_gone<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    mut out: DriveDocument,
    budget: &Budget<'_>,
) -> Result<DriveDocument, BackendError> {
    let result = read_document(reader, doc, &mut out, budget);
    reader.release(doc);
    match result {
        Ok(()) => Ok(out),
        Err(BackendError::NotFound { .. }) => {
            out.state = TableState::Gone;
            Ok(out)
        }
        Err(e) => Err(e),
    }
}

/// Whether the document read as `doc` is the asked one, `focus`.
fn is_focus(focus: &DriveDocument, doc: &DriveDocument) -> bool {
    match (focus.full_path.as_deref(), doc.full_path.as_deref()) {
        (Some(""), Some("")) => matches!(
            (focus.name.as_deref(), doc.name.as_deref()),
            (Some(a), Some(b)) if same_file_name(a, b)
        ),
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => same_file_name(a, b),
        _ => false,
    }
}

/// The asked document, read first; `None` when no document is active.
fn read_focus<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    budget: &Budget<'_>,
) -> Result<Option<DriveDocument>, BackendError> {
    let Some(checked) = checked_document(reader, target)? else { return Ok(None) };
    let index = match target {
        DocumentRef::At { index, .. } => Some(*index),
        DocumentRef::Active => None,
    };
    let mut out = DriveDocument::new(index, TableState::Read);
    out.focus = true;
    read_or_gone(reader, checked.handle, out, budget).map(Some)
}

/// What the open document at one position turned out to be.
enum Listed {
    /// The asked document, read already; its position is noted.
    Focus,
    /// Another document, to read: its handle and what is known of it.
    Other(Handle, DriveDocument),
    /// A document that was not given or went away: only a record of it is kept.
    Record(TableState),
    /// Another document, with the cap on documents reached (`full`): not read.
    OverCap,
}

/// The document at `index` of `documents`. One that goes away here is recorded, not an error.
fn listed<A: Automation>(
    reader: &mut Reader<'_, A>,
    documents: Handle,
    (index, full): (usize, bool),
    focus: Option<&mut DriveDocument>,
) -> Result<Listed, BackendError> {
    let doc = match reader.item(documents, index.saturating_add(1)) {
        Ok(Some(doc)) => doc,
        Ok(None) => return Ok(Listed::Record(TableState::Unreadable)),
        Err(BackendError::NotFound { .. }) => return Ok(Listed::Record(TableState::Gone)),
        Err(e) => return Err(e),
    };
    let (name, full_path) = match reader.identity(doc, "Document") {
        Ok(identity) => identity,
        Err(e) => {
            reader.release(doc);
            return match e {
                BackendError::NotFound { .. } => Ok(Listed::Record(TableState::Gone)),
                e => Err(e),
            };
        }
    };
    let mut seen = DriveDocument::new(Some(index), TableState::Read);
    seen.name = name;
    seen.full_path = full_path;
    if let Some(focus) = focus
        && is_focus(focus, &seen)
    {
        focus.index = Some(index);
        reader.release(doc);
        return Ok(Listed::Focus);
    }
    if full {
        reader.release(doc);
        return Ok(Listed::OverCap);
    }
    Ok(Listed::Other(doc, seen))
}

/// The other open documents, after the asked one.
fn read_others<A: Automation>(
    reader: &mut Reader<'_, A>,
    read: &mut DrivesRead,
    budget: &Budget<'_>,
) -> Result<(), BackendError> {
    let documents = reader.documents()?;
    let Some(open) = count(reader, documents, "Documents.Count")? else {
        reader.release(documents);
        return Err(BackendError::Unsupported { what: "Documents.Count".to_owned() });
    };
    read.open = open;
    for index in 0..open {
        if budget.out_of_time() {
            read.stopped = Some(Stop::Time);
            break;
        }
        let full = read.documents.len() >= budget.options.max_documents;
        match listed(reader, documents, (index, full), read.documents.iter_mut().find(|d| d.focus))
        {
            Ok(Listed::Focus) => {}
            Ok(Listed::Other(doc, seen)) => match read_or_gone(reader, doc, seen, budget) {
                Ok(done) => read.documents.push(done),
                Err(e) => {
                    reader.release(documents);
                    return Err(e);
                }
            },
            Ok(Listed::Record(state)) if !full => {
                read.documents.push(DriveDocument::new(Some(index), state));
            }
            Ok(Listed::Record(_) | Listed::OverCap) => {
                read.stopped = Some(Stop::Cap);
                break;
            }
            Err(e) => {
                reader.release(documents);
                return Err(e);
            }
        }
    }
    reader.release(documents);
    Ok(())
}

/// [`Backend::drives`](crate::backend::Backend::drives) over a [`Reader`]; `clock` gives the
/// time since a fixed start, so tests can fix it.
pub(super) fn read_drives<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    options: &DrivesOptions,
    clock: &dyn Fn() -> Duration,
) -> Result<DrivesRead, BackendError> {
    let budget = Budget { clock, started: clock(), options: *options };
    let calls_before = reader.reads();
    let mut read = DrivesRead::default();
    read.documents.extend(read_focus(reader, target, &budget)?);
    read_others(reader, &mut read, &budget)?;
    read.stats = DriveStats {
        entries: read.documents.iter().fold(0, |n, d| n.saturating_add(d.entries.len())),
        calls: reader.reads().saturating_sub(calls_before),
        elapsed: clock().saturating_sub(budget.started),
    };
    Ok(read)
}

#[cfg(test)]
mod tests;
