// SPDX-License-Identifier: MIT OR Apache-2.0
//! The body's volume and shell count, read before and after every change of the modeling
//! tools (issue 63).
//!
//! # Members used
//!
//! Measured on Solid Edge 2026.
//!
//! - `Models.Item(1)` (method), `Model.Body` (property), `Body.Shells` -> `Shells.Count`.
//! - `Model.ComputePhysicalPropertiesWithSpecifiedDensity(density, accuracy, out volume,
//!   out area, out mass, in out centre of gravity, in out centre of volume, in out global
//!   moments, in out principal moments, in out principal axes, in out radii of gyration,
//!   out relative accuracy achieved, out status)`: a method on the model, not the body, with
//!   no return value. The outputs go by reference typed as declared: three `VT_R8`, six arrays
//!   of `VT_R8` that start empty, one `VT_R8` and one `VT_I4`. Status 0 is a success. The
//!   volume is in cubic metres, as `Body.Volume`; the call takes about 16 ms on a block and
//!   does not mark the document dirty. Only the volume is kept; the session frees the arrays.
//! - `Body.Volume` (property): the fallback. It is approximate on curved faces (a beveled hex
//!   bolt: 0.09904759 against the exact 0.09904438 in^3).
//!
//! # Fallback
//!
//! When the method is refused (not found on another version, an exception, a value of another
//! type), answers a status other than 0, or no positive volume, the volume is read from
//! `Body.Volume` and marked [`VolumeAccuracy::Approximate`]. A lost connection, a busy refusal,
//! a timeout or a model that went away still end the call as an error.

use std::iter::repeat_n;

use se_com::automation::{Argument, ByRef, ByRefElement, ByRefKind, Handle, Value};

use crate::backend::BackendError;
use crate::backend::com::properties::{count, item};
use crate::backend::com::{Automation, Object, Reader, degrades, fatal};
use crate::backend::modeling::VolumeAccuracy;

/// The accuracy the volume is computed at (Solid Edge takes a share between 0 and 1); measured
/// exact to 8 digits on a beveled hex bolt, and no slower than 0.99 on a block.
const VOLUME_ACCURACY: f64 = 0.9999;
/// The density sent; the mass is not used.
const DENSITY: f64 = 1.0;
/// The method that computes the volume.
pub(super) const PHYSICAL_PROPERTIES: &str = "ComputePhysicalPropertiesWithSpecifiedDensity";
/// It, for errors.
const PHYSICAL_PROPERTIES_WHAT: &str = "Model.ComputePhysicalPropertiesWithSpecifiedDensity";
/// The `double` outputs before the arrays: volume, area and mass.
const SCALAR_OUTPUTS: usize = 3;
/// The `in out` arrays of doubles: centre of gravity, centre of volume, global moments,
/// principal moments, principal axes and radii of gyration.
const ARRAY_OUTPUTS: usize = 6;
/// Where the volume is among the by-reference outputs (the first).
const VOLUME_OUTPUT: usize = 0;
/// Where the status is among the by-reference outputs (the last of eleven).
const STATUS_OUTPUT: usize = 10;
/// The status of a successful computation.
const STATUS_OK: i64 = 0;

/// A body's volume as read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct VolumeRead {
    /// In cubic metres; `None` with no body or when not answered.
    pub(super) volume: Option<f64>,
    /// How it was read; accurate also when nothing was read.
    pub(super) accuracy: VolumeAccuracy,
}

/// The first model's body after a change.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct BodyFacts {
    /// Its volume.
    pub(super) volume: VolumeRead,
    /// Its number of shells (one for a connected body), `None` when not answered.
    pub(super) shells: Option<usize>,
}

/// One by-reference output of `element`, starting from zero (an empty array for an array).
fn output(element: ByRefElement, array: bool) -> Argument {
    Argument::ByRef(ByRef { kind: ByRefKind { element, array }, start: None })
}

/// The arguments of [`PHYSICAL_PROPERTIES`], typed as declared.
fn physical_arguments() -> Vec<Argument> {
    let mut args = vec![
        Argument::Value(Value::Float(DENSITY)),
        Argument::Value(Value::Float(VOLUME_ACCURACY)),
    ];
    args.extend(repeat_n(output(ByRefElement::F64, false), SCALAR_OUTPUTS));
    args.extend(repeat_n(output(ByRefElement::F64, true), ARRAY_OUTPUTS));
    args.push(output(ByRefElement::F64, false));
    args.push(output(ByRefElement::I32, false));
    args
}

/// The volume among the outputs when the status is 0 and the volume a positive number.
fn computed_volume(outputs: &[Value]) -> Option<f64> {
    if outputs.get(STATUS_OUTPUT) != Some(&Value::Int(STATUS_OK)) {
        return None;
    }
    match outputs.get(VOLUME_OUTPUT) {
        Some(Value::Float(v)) if v.is_finite() && *v > 0.0 => Some(*v),
        _ => None,
    }
}

/// The model's volume through [`PHYSICAL_PROPERTIES`] at [`VOLUME_ACCURACY`]; `None` when the
/// method was refused or gave no volume (see the module notes), an error only for a lost
/// connection, a busy refusal, a timeout or a model that went away.
fn computed<A: Automation>(
    reader: &mut Reader<'_, A>,
    model: Handle,
) -> Result<Option<f64>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    let args = physical_arguments();
    match reader.auto.call_by_ref(model.into(), PHYSICAL_PROPERTIES, &args) {
        Ok(answer) => {
            // Nothing here answers objects; any that came are released with the reader.
            reader.track(&answer.value);
            answer.outputs.iter().for_each(|o| reader.track(o));
            Ok(computed_volume(&answer.outputs))
        }
        Err(e) if degrades(&e) => Ok(None),
        Err(e) => Err(fatal(e, PHYSICAL_PROPERTIES_WHAT)),
    }
}

/// The volume of `model`, whose body is `body`: computed, else `Body.Volume` (approximate).
fn read_volume<A: Automation>(
    reader: &mut Reader<'_, A>,
    model: Handle,
    body: Handle,
) -> Result<VolumeRead, BackendError> {
    if let Some(volume) = computed(reader, model)? {
        return Ok(VolumeRead { volume: Some(volume), accuracy: VolumeAccuracy::Accurate });
    }
    let volume = reader.float(body.into(), "Volume", "Body.Volume")?;
    let accuracy = match volume {
        Some(_) => VolumeAccuracy::Approximate,
        None => VolumeAccuracy::Accurate,
    };
    Ok(VolumeRead { volume, accuracy })
}

/// The volume of `model` and its body, or nothing without a body. Releases `model`.
fn model_volume<A: Automation>(
    reader: &mut Reader<'_, A>,
    model: Handle,
) -> Result<(VolumeRead, Option<Handle>), BackendError> {
    let body = reader.object(model.into(), "Body", "Model.Body")?;
    let Object::Some(body) = body else {
        reader.release(model);
        return Ok((VolumeRead::default(), None));
    };
    let volume = read_volume(reader, model, body)?;
    reader.release(model);
    Ok((volume, Some(body)))
}

/// The first model's body volume and number of shells, nothing when not answered.
pub(super) fn body_facts<A: Automation>(
    reader: &mut Reader<'_, A>,
    models: Handle,
) -> Result<BodyFacts, BackendError> {
    let Some(model) = item(reader, models, 0, "Models.Item")? else {
        return Ok(BodyFacts::default());
    };
    let (volume, Some(body)) = model_volume(reader, model)? else {
        return Ok(BodyFacts::default());
    };
    let shells = match reader.object(body.into(), "Shells", "Body.Shells")? {
        Object::Some(shells) => {
            let n = count(reader, shells, "Shells.Count")?;
            reader.release(shells);
            n
        }
        Object::Nothing | Object::Unknown => None,
    };
    reader.release(body);
    Ok(BodyFacts { volume, shells })
}

/// The first model's body volume; nothing with no body.
pub(super) fn body_volume<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<VolumeRead, BackendError> {
    let Object::Some(models) = reader.object(doc.into(), "Models", "PartDocument.Models")? else {
        return Ok(VolumeRead::default());
    };
    let has_model = count(reader, models, "Models.Count")?.is_some_and(|n| n > 0);
    let model = if has_model { item(reader, models, 0, "Models.Item")? } else { None };
    reader.release(models);
    let Some(model) = model else { return Ok(VolumeRead::default()) };
    let (volume, body) = model_volume(reader, model)?;
    if let Some(body) = body {
        reader.release(body);
    }
    Ok(volume)
}
