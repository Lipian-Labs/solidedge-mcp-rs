// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_data_files`' reads from Solid Edge: the configured locations and the material libraries.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026; all are reads.
//!
//! - `Application.GetGlobalParameter(constant, out value)`: a method with no return value; the
//!   value comes back through a by-reference `VARIANT`, a path as text, or empty. Only the
//!   constants of [`LOCATIONS`](crate::backend::data_files::LOCATIONS) are sent: the request names
//!   a set, never a number, so the system information setting (46, which holds user, company and
//!   computer names) cannot be asked for.
//! - The material table (the `materials` submodule).
//!
//! # Failures
//!
//! A refusal of one read (a missing member, an exception, an answer of another type) does not
//! fail the call: that location is "not set" with the reason, that library is unreadable. A
//! busy, timed-out or lost Solid Edge fails the call as any other read does; when Solid Edge is
//! not running the first read fails with `NotRunning`.

use se_com::automation::{Argument, ByRef, ByRefElement, ByRefKind, Target, Value};

use super::{Automation, Reader, degrades, fatal};
use crate::backend::BackendError;
use crate::backend::data_files::{
    DataFilesRead, DataFilesRequest, Location, LocationRead, LocationValue,
};

mod materials;

/// The method that reads one setting.
const GET_GLOBAL_PARAMETER: &str = "GetGlobalParameter";
/// It, for errors.
const GET_GLOBAL_PARAMETER_WHAT: &str = "Application.GetGlobalParameter";

/// One by-reference output of `element`, sent empty.
fn output(element: ByRefElement) -> Argument {
    Argument::ByRef(ByRef { kind: ByRefKind { element, array: false }, start: None })
}

/// A method call with by-reference arguments whose objects are recorded by the reader; its
/// outputs, or `Ok(Err(reason))` when Solid Edge refused it.
fn call_outputs<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Target,
    (method, what): (&str, &str),
    args: &[Argument],
) -> Result<Result<Vec<Value>, String>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    match reader.auto.call_by_ref(target, method, args) {
        Ok(answer) => {
            reader.track(&answer.value);
            answer.outputs.iter().for_each(|output| reader.track(output));
            Ok(Ok(answer.outputs))
        }
        Err(error) if degrades(&error) => Ok(Err(format!("Solid Edge refused {method}: {error}"))),
        Err(error) => Err(fatal(error, what)),
    }
}

/// What one answer of `GetGlobalParameter` means.
fn location_value(answer: Option<&Value>) -> LocationValue {
    match answer {
        Some(Value::Str(text)) if !text.trim().is_empty() => {
            LocationValue::Path(text.trim().to_owned())
        }
        Some(Value::Str(_) | Value::Empty | Value::Null | Value::Nothing) | None => {
            LocationValue::NotSet
        }
        Some(_) => {
            LocationValue::Refused("Solid Edge answered a value that is not text".to_owned())
        }
    }
}

/// One location's setting.
fn read_location<A: Automation>(
    reader: &mut Reader<'_, A>,
    location: Location,
) -> Result<LocationRead, BackendError> {
    let args = [Argument::Value(Value::Int(location.constant)), output(ByRefElement::Variant)];
    let names = (GET_GLOBAL_PARAMETER, GET_GLOBAL_PARAMETER_WHAT);
    let value = match call_outputs(reader, Target::Root, names, &args)? {
        Ok(outputs) => location_value(outputs.first()),
        Err(reason) => LocationValue::Refused(reason),
    };
    Ok(LocationRead { location, value })
}

/// The locations and material libraries `request` asks for.
///
/// # Errors
///
/// Only those that fail every read (not running, busy, timeout, lost connection).
pub(super) fn read_data_files<A: Automation>(
    reader: &mut Reader<'_, A>,
    request: &DataFilesRequest,
) -> Result<DataFilesRead, BackendError> {
    let mut locations = Vec::new();
    for location in request.locations.list() {
        locations.push(read_location(reader, location)?);
    }
    let materials = if request.materials { Some(materials::read_materials(reader)?) } else { None };
    Ok(DataFilesRead { locations, materials })
}

#[cfg(test)]
mod tests;
