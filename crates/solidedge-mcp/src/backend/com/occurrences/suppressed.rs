// SPDX-License-Identifier: MIT OR Apache-2.0
//! The suppressed occurrences of an assembly's top level, which are not in its `Occurrences`
//! collection: one call of the document's `GetSuppressedComponents`, then `Name`,
//! `OccurrenceID` and `OccurrenceFileName` of each `SuppressComponent` it returned.
//!
//! # The call
//!
//! `GetSuppressedComponents(ComponentType, out SuppressedComponentCount, out
//! SuppressedComponents)` returns no value; the count comes back through a by-reference
//! `long` and the components through a by-reference typed array of objects, both sent empty.
//! Measured on Solid Edge 2026 with `ComponentType` 0 (all): count 0 and an empty array with
//! nothing suppressed, count 1 and one `SuppressComponent` with one suppressed.
//!
//! # Failures
//!
//! A refusal (the method missing on an older version, an exception, an answer of another type)
//! does not fail the listing: it becomes [`Suppressed::Unknown`] with the reason. A busy,
//! timed-out or lost Solid Edge, or a document that went away, fails the call as any other
//! read does. `OccurrenceDocument`, which may load the referenced file, is never read. Every
//! component object is released after it is read; those past the cap at once.

use se_com::automation::{
    Argument, AutomationError, ByRef, ByRefElement, ByRefKind, Handle, Target, Value,
};

use super::super::{Automation, Reader, degrades, fatal};
use crate::backend::BackendError;
use crate::backend::occurrences::{Suppressed, SuppressedComponent};

/// The method's name.
const METHOD: &str = "GetSuppressedComponents";
/// The method as errors name it.
const METHOD_WHAT: &str = "AssemblyDocument.GetSuppressedComponents";
/// `ComponentType`: every kind of component (`AssemblyComponentTypeConstants`).
const ALL_COMPONENTS: i64 = 0;

/// What to read of the suppressed occurrences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Want {
    /// Only how many there are (a bill of materials).
    Count,
    /// How many, and the fields of at most `cap` of them (the occurrence listing).
    List {
        /// The most components whose fields are read.
        cap: usize,
    },
}

/// The arguments: the component type by value, then the two outputs, sent empty.
fn arguments() -> [Argument; 3] {
    let output = |element: ByRefElement, array: bool| ByRef {
        kind: ByRefKind { element, array },
        start: None,
    };
    [
        Argument::Value(Value::Int(ALL_COMPONENTS)),
        Argument::ByRef(output(ByRefElement::I32, false)),
        Argument::ByRef(output(ByRefElement::Object, true)),
    ]
}

/// The call's outputs, their objects recorded by the reader; `Ok(Err(reason))` when Solid Edge
/// refused it.
fn call<A: Automation>(
    reader: &mut Reader<'_, A>,
    document: Handle,
) -> Result<Result<Vec<Value>, String>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    match reader.auto.call_by_ref(Target::from(document), METHOD, &arguments()) {
        Ok(answer) => {
            reader.track(&answer.value);
            answer.outputs.iter().for_each(|output| reader.track(output));
            Ok(Ok(answer.outputs))
        }
        Err(error) if degrades(&error) => Ok(Err(format!("Solid Edge refused {METHOD}: {error}"))),
        // More suppressed components than this session can hold at once: the listing still
        // answers, without them.
        Err(error @ AutomationError::HandleTableFull { .. }) => {
            Ok(Err(format!("too many suppressed components to read at once: {error}")))
        }
        Err(error) => Err(fatal(error, METHOD_WHAT)),
    }
}

/// One component's fields.
fn component<A: Automation>(
    reader: &mut Reader<'_, A>,
    handle: Handle,
) -> Result<SuppressedComponent, BackendError> {
    let target = Target::from(handle);
    Ok(SuppressedComponent {
        name: reader.string(target, "Name", "SuppressComponent.Name")?,
        id: reader.integer(target, "OccurrenceID", "SuppressComponent.OccurrenceID")?,
        file: reader.string(
            target,
            "OccurrenceFileName",
            "SuppressComponent.OccurrenceFileName",
        )?,
    })
}

/// The suppressed occurrences of the assembly `document` (its top level), as `want` asks.
///
/// # Errors
///
/// Only those that fail every read (busy, timeout, lost connection, the document gone); a
/// refusal is [`Suppressed::Unknown`].
pub(super) fn read_suppressed<A: Automation>(
    reader: &mut Reader<'_, A>,
    document: Handle,
    want: Want,
) -> Result<Suppressed, BackendError> {
    let outputs = match call(reader, document)? {
        Ok(outputs) => outputs,
        Err(reason) => return Ok(Suppressed::Unknown { reason }),
    };
    let mut outputs = outputs.into_iter();
    let declared = match outputs.next() {
        Some(Value::Int(n)) => usize::try_from(n).ok(),
        _ => None,
    };
    let objects: Vec<Handle> = match outputs.next() {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_handle).collect(),
        _ => Vec::new(),
    };
    let cap = match want {
        Want::Count => 0,
        Want::List { cap } => cap,
    };
    let mut components = Vec::new();
    for &handle in &objects {
        if components.len() < cap {
            components.push(component(reader, handle)?);
        }
        reader.release(handle);
    }
    Ok(Suppressed::Read {
        count: declared.unwrap_or(objects.len()),
        capped: matches!(want, Want::List { .. }) && objects.len() > cap,
        components,
    })
}
