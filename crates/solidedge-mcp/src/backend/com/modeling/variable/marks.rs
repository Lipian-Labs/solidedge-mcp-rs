// SPDX-License-Identifier: MIT OR Apache-2.0
//! The exposure and the comment of an entry of the variable table, for `se_variable_set`:
//! read, checked against the other entries' exposed names, put, and read back.
//!
//! # Members used
//!
//! An entry (a variable or a named dimension): `Expose` (read-write, a number: 0 or 1),
//! `ExposeName` (read-write, text), `SetComment(text)` and `GetComment()` (methods). The other
//! entries come from `Variables.Query` as `se_variables` reads them: `Count`, `Item`, each
//! entry's name, `Expose`, and `ExposeName` when it is exposed.
//!
//! Measured on Solid Edge 2026: putting `ExposeName` also sets `Expose` to 1; putting
//! `Expose` to 1 gives an entry without an exposed name its own name, and putting it back to 0
//! keeps the name; an empty comment clears the comment. An exposed name that another exposed
//! entry has is refused with a MESSAGE BOX, so it is never sent: `preflight` reads the other
//! entries before the value or formula step, and the call is refused with nothing changed
//! when one of them has the name, or when one of them does not answer whether it is exposed
//! or under which name. The puts follow the value or formula step.

use se_com::automation::{Handle, Target, Value};

use super::super::naming::{Refused, attempt};
use super::{Place, read_entry, translate};
use crate::backend::BackendError;
use crate::backend::com::properties::{call_value, count, item};
use crate::backend::com::variables::{entry_name, exposed, query_args};
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::formula::same;
use crate::backend::variable_set::marks::{implicit_name, same_exposed};
use crate::backend::variable_set::{
    ExposeBlock, MAX_SCAN, Marks, MarksDone, MarksState, SetResult, VariableRefusal,
    VariableSetSpec,
};

/// What an entry without a name is called in a refusal.
const UNNAMED: &str = "an entry without a name";

/// Set only the exposure and comment of an existing entry; a name the table does not have is
/// refused, because nothing was given to add it with.
pub(super) fn keep<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    spec: &VariableSetSpec,
) -> Result<Result<SetResult, VariableRefusal>, BackendError> {
    if at.entry.is_none() {
        return Ok(Err(VariableRefusal::NotThere));
    }
    if let Some(block) = preflight(reader, at, &spec.marks)? {
        return Ok(Err(VariableRefusal::Exposure(block)));
    }
    let marks = set(reader, at, &spec.marks)?;
    let entry = read_entry(reader, at.variables, at.name)?;
    Ok(Ok(SetResult { entry, marks, ..SetResult::default() }))
}

/// Why the entry of the place cannot be exposed as `marks` asks; `None` when it can, or when
/// `marks` does not expose it. Run before anything is sent: it only reads. A new variable has
/// no entry yet; without an asked name it would be exposed under its own name.
pub(super) fn preflight<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    marks: &Marks,
) -> Result<Option<ExposeBlock>, BackendError> {
    if !marks.exposes() {
        return Ok(None);
    }
    let wanted = match (&marks.expose_name, at.entry) {
        (Some(name), _) => Some(name.clone()),
        (None, None) => Some(at.name.to_owned()),
        (None, Some(entry)) => {
            let held = reader.string(entry.into(), "ExposeName", "Variable.ExposeName")?;
            implicit_name(held.as_deref(), at.name)
        }
    };
    match wanted {
        Some(wanted) => blocked(reader, at, &wanted),
        None => Ok(Some(ExposeBlock::OwnNameUnread)),
    }
}

/// Put the exposure and comment `marks` asks for on the entry of the place and read them
/// back; `None` when it asks for none. [`preflight`] ran before.
pub(super) fn set<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    marks: &Marks,
) -> Result<Option<MarksDone>, BackendError> {
    if marks.is_empty() {
        return Ok(None);
    }
    let Some(entry) = translate(reader, at.variables, at.name)? else {
        return Ok(Some(MarksDone::NotFound));
    };
    let done = set_on(reader, (entry, at.name), marks);
    reader.release(entry);
    done.map(Some)
}

/// Read, put, and read back.
fn set_on<A: Automation>(
    reader: &mut Reader<'_, A>,
    (entry, own): (Handle, &str),
    marks: &Marks,
) -> Result<MarksDone, BackendError> {
    let before = state(reader, entry)?;
    let refused = put_all(reader, (entry, own), marks)?;
    let after = state(reader, entry)?;
    Ok(MarksDone::Put { before, after, refused })
}

/// An entry's exposure, exposed name (also when it is not exposed) and comment.
fn state<A: Automation>(
    reader: &mut Reader<'_, A>,
    entry: Handle,
) -> Result<MarksState, BackendError> {
    let t = Target::from(entry);
    let is_exposed = exposed(reader, t)?;
    let expose_name = reader.string(t, "ExposeName", "Variable.ExposeName")?;
    let comment = match call_value(reader, t, "GetComment", &[], "Variable.GetComment")? {
        Some(Value::Str(text)) => Some(text),
        Some(Value::Empty | Value::Null) => Some(String::new()),
        _ => None,
    };
    Ok(MarksState { exposed: is_exposed, expose_name, comment })
}

/// Why the exposed name `wanted` cannot be put: another exposed entry has it, or the other
/// entries could not all be read. `None` when it is free.
fn blocked<A: Automation>(
    reader: &mut Reader<'_, A>,
    at: &Place<'_>,
    wanted: &str,
) -> Result<Option<ExposeBlock>, BackendError> {
    let args = query_args();
    let query = call_value(reader, at.variables.into(), "Query", &args, "Variables.Query")?;
    // Without the query only the variables are listed, so the dimensions stay unread.
    let Some(Value::Object(list)) = query else {
        return Ok(Some(ExposeBlock::Unchecked { read: 0, total: None }));
    };
    let total = count(reader, list, "Variables.Count")?;
    let mut read = 0usize;
    let mut by = None;
    for position in 0..total.unwrap_or(0).min(MAX_SCAN) {
        let Some(var) = item(reader, list, position, "Variables.Item")? else { continue };
        let other = other(reader, var, (at.name, wanted))?;
        reader.release(var);
        match other {
            Other::Free => read = read.saturating_add(1),
            Other::Unread => {}
            Other::Holds(name) => {
                by = Some(name);
                break;
            }
        }
    }
    reader.release(list);
    Ok(match by {
        Some(by) => Some(ExposeBlock::Taken { name: wanted.to_owned(), by }),
        None if total != Some(read) => Some(ExposeBlock::Unchecked { read, total }),
        None => None,
    })
}

/// What one entry of the table means for an exposed name.
enum Other {
    /// It is the entry itself, is not exposed, or is exposed under another name.
    Free,
    /// It is exposed under the name; this is its own name.
    Holds(String),
    /// Whether it is exposed, or its exposed name, was not answered.
    Unread,
}

/// What the entry `var` means for exposing the entry `own` as `wanted`.
fn other<A: Automation>(
    reader: &mut Reader<'_, A>,
    var: Handle,
    (own, wanted): (&str, &str),
) -> Result<Other, BackendError> {
    let name = entry_name(reader, var)?.map(|n| n.text);
    if name.as_deref().is_some_and(|n| same(n, own)) {
        return Ok(Other::Free);
    }
    let t = Target::from(var);
    match exposed(reader, t)? {
        Some(false) => return Ok(Other::Free),
        None => return Ok(Other::Unread),
        Some(true) => {}
    }
    Ok(match reader.string(t, "ExposeName", "Variable.ExposeName")? {
        None => Other::Unread,
        Some(held) if same_exposed(&held, wanted) => {
            Other::Holds(name.unwrap_or_else(|| UNNAMED.to_owned()))
        }
        Some(_) => Other::Free,
    })
}

/// Put the exposed name, or else the exposure, and the comment; what Solid Edge refused, in
/// words.
fn put_all<A: Automation>(
    reader: &mut Reader<'_, A>,
    (entry, own): (Handle, &str),
    marks: &Marks,
) -> Result<Vec<String>, BackendError> {
    let mut steps: Vec<(Act, &str, Value, &str)> = Vec::new();
    if let Some(name) = &marks.expose_name {
        let what = "Variable.ExposeName (put)";
        steps.push((Act::Put, "ExposeName", Value::Str(name.clone()), what));
    } else if let Some(expose) = marks.expose {
        let what = "Variable.Expose (put)";
        steps.push((Act::Put, "Expose", Value::Int(i64::from(expose)), what));
    }
    if let Some(comment) = &marks.comment {
        let what = "Variable.SetComment";
        steps.push((Act::Call, "SetComment", Value::Str(comment.clone()), what));
    }
    let mut refused = Vec::new();
    for (how, member, value, what) in steps {
        match attempt(reader, how, entry.into(), (member, &[value]), what)? {
            Ok(Value::Object(handle)) => reader.release(handle),
            Ok(_) => {}
            Err(Refused::Known(code)) => {
                refused.push(format!("{what} was refused: {}", code.words(own)));
            }
            Err(Refused::Other(text)) => refused.push(text),
        }
    }
    Ok(refused)
}
