// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of the modeling tools and their session registry.
//!
//! # The registry
//!
//! The documents `se_part_new` created, the sketches `se_sketch` ended and the reference
//! planes `se_plane` made, by id, with the handles the later calls need (document; profile and
//! axis of revolution; plane). These are the only handles kept past a call; every other
//! object a call obtains goes through the [`Reader`] and is released before the call returns,
//! also on error. When a call finds the connection lost the registry is cleared (the session
//! has dropped every handle by then). Documents the user closed in Solid Edge are dropped when
//! a cap would refuse and when a call fails on an object that went away (see `closed`).
//!
//! # Members used
//!
//! All checked in the API index built from the installed type libraries; the sequence follows
//! the SDK's revolved-protrusion samples.
//!
//! - `Documents.Add(ProgID)` (method; `SolidEdge.PartDocument`).
//! - Part document: `ModelingMode` (read-write property, `ModelingModeConstants`; put to 2,
//!   ordered, only when a new document reads 1, synchronous), `RefPlanes`, `ProfileSets`,
//!   `Models`, `DesignEdgebarFeatures` (read-only properties).
//! - `RefPlanes.Count` (property), `RefPlanes.Item(index)` (method, 1-based), `RefPlane.Name`.
//! - `ProfileSets.Add()` (method) -> `ProfileSet.Profiles` (property) -> `Profiles.Add(plane)`
//!   (method) -> `Profile`.
//! - Profile: `Lines2d`, `Arcs2d`, `Circles2d`, `Relations2d` (read-only properties);
//!   `Lines2d.AddBy2Points(x1, y1, x2, y2)`, `Arcs2d.AddByCenterStartEnd(xc, yc, xs, ys, xe,
//!   ye)`, `Circles2d.AddByCenterRadius(x, y, r)`, `Relations2d.AddKeypoint(o1, k1, o2, k2)`
//!   (methods); `Profile.SetAxisOfRevolution(line)` (method, returns the `RefAxis`);
//!   `Profile.End(ProfileValidationType)` (method, returns 0 for a valid profile).
//! - First feature: `Models.AddFiniteExtrudedProtrusion(1, profiles, side, distance)` or
//!   `Models.AddFiniteRevolvedProtrusion(1, profiles, axis, side, angle)` (methods;
//!   `profiles` is declared `SAFEARRAY(IDispatch*)*`, sent as a typed `VT_DISPATCH` array).
//! - Later features: `Models.Count`, `Models.Item(1)` (method), `Model.ExtrudedProtrusions` /
//!   `Model.RevolvedProtrusions` (properties), their `AddFinite(profile, [axis,] profile side,
//!   plane side, distance or angle)` (methods; profile side `igLeft` as in the samples).
//! - Dimension: created driven, so `Constraint` (read-write) is put to true after its `Value` is
//!   checked against the drawn size; `MeasurementAxisDirection` (read-write) is put to true on a
//!   distance, which otherwise measures along the base axis for some points (measured);
//!   `Delete()` for one that cannot drive. `ProfileSet.IsUnderDefined` (read-only).
//! - After a change: `Profile.Visible` put to false on the profile a feature used, and the
//!   window is framed (see [`view`](super::view)).
//! - Re-read: the feature list members `se_features` reads, and the body's volume (cubic
//!   metres, computed through `Model.ComputePhysicalPropertiesWithSpecifiedDensity`, else
//!   `Body.Volume`) and `Body.Shells` -> `Shells.Count`: the members listed in `volume`.
//! - Cutouts: the members listed in `cutout`.
//! - Through-all and through-next extrusions: the members listed in `extent`; from/to ones
//!   also those in `from_to`.
//! - Holes (`se_hole`): the members listed in `hole`.
//! - Suppression (`se_feature_suppress`): the members listed in `suppress`.
//! - Sweeps (`se_sweep`): the members listed in `sweep`.
//! - Reference planes (`se_plane`): the members listed in `plane`.
//! - The construction lines of a sketch on an angled plane, and the frame of a sketch on a
//!   made plane: the members listed in `sketch`'s `axes` and `frame`.
//!
//! # Layout
//!
//! This file holds [`run`], [`part_new`] and the small helpers the others share; the registry
//! is in `registry`, sketches in `sketch`, their relations and dimensions in `constrain`, and
//! the features in `feature` and `cutout`, the body's volume in `volume`; `se_variable_set` is
//! in `variable`, and naming a dimension in `naming`. `added` holds what an error says once a
//! feature may be in the model, `unfinished` the clean-up of a failed sketch and `closed` the
//! documents closed by hand. `plane` adds the reference planes of `se_plane`.

use se_com::automation::{Handle, Target, Value};

use self::added::noted;
use self::closed::{after_gone, has_room, went_away};
use super::{Act, Automation, BackendError, ItemAccess, Reader};
use crate::backend::DocumentKind;
use crate::backend::modeling::{DocId, MAX_DOCUMENTS, NewPart, PART_PROG_ID};

pub(super) use closed::{drop_doc, gone};
pub(super) use cutout::{cut_extrude, cut_revolve};
pub(super) use feature::{extrude, revolve};
pub(super) use hole::hole;
pub(super) use plane::plane;
pub(super) use registry::{Registry, forget_all};
pub(super) use sketch::sketch;
pub(super) use suppress::feature_suppress;
pub(super) use sweep::sweep;
pub(super) use variable::variable_set;

/// `ModelingModeConstants`: synchronous and ordered.
const MODE_SYNCHRONOUS: i64 = 1;
/// See [`MODE_SYNCHRONOUS`].
const MODE_ORDERED: i64 = 2;

/// Run one modeling call with a [`Reader`] (released when it returns) and the registry, which
/// is cleared when the call finds the connection lost. A call that failed on an object that
/// went away drops the documents closed in Solid Edge (see `closed`).
pub(super) fn run<A: Automation, T>(
    auto: &A,
    leftover: &mut Vec<Handle>,
    item: &mut Option<ItemAccess>,
    registry: &mut Registry,
    act: impl FnOnce(&mut Reader<'_, A>, &mut Registry) -> Result<T, BackendError>,
) -> Result<T, BackendError> {
    let mut reader = Reader::new(auto, leftover, item);
    let result = match act(&mut reader, registry) {
        Err(e) if went_away(&e) => Err(after_gone(&mut reader, registry, e)),
        other => other,
    };
    drop(reader);
    if matches!(result, Err(BackendError::Disconnected { .. })) {
        forget_all(auto, registry, leftover);
    }
    result
}

/// The object a member answered, or a failure naming it.
fn object(value: Value, what: &str) -> Result<Handle, BackendError> {
    match value {
        Value::Object(handle) => Ok(handle),
        other => Err(BackendError::Failed {
            cause: format!("{what} answered {} instead of an object", value_word(&other)),
        }),
    }
}

fn value_word(value: &Value) -> &'static str {
    match value {
        Value::Empty | Value::Null | Value::Nothing => "nothing",
        Value::Int(_) | Value::Float(_) => "a number",
        Value::Str(_) => "a string",
        _ => "another value",
    }
}

fn integer(value: &Value, what: &str) -> Result<i64, BackendError> {
    match value {
        Value::Int(n) => Ok(*n),
        other => Err(BackendError::Failed {
            cause: format!("{what} answered {} instead of a number", value_word(other)),
        }),
    }
}

/// A get of an object.
fn get_object<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Handle,
    member: &str,
    what: &str,
) -> Result<Handle, BackendError> {
    object(reader.act(Act::Get, target.into(), member, &[], what)?, what)
}

/// A method call answering an object.
fn call_object<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Handle,
    member: &str,
    args: &[Value],
    what: &str,
) -> Result<Handle, BackendError> {
    object(reader.act(Act::Call, target.into(), member, args, what)?, what)
}

/// A refusal to record (the add failed for this one item), or an error that ends the call.
fn refusal(e: BackendError) -> Result<String, BackendError> {
    match e {
        BackendError::Failed { cause } => Ok(cause),
        other => Err(other),
    }
}

/// Adds a failed call's note that the new part exists and is registered, whatever the kind of
/// the error (a timeout or a busy refusal too, issue 60). A lost connection passes unchanged:
/// the registry is cleared then.
fn noting(id: DocId) -> impl Fn(BackendError) -> BackendError {
    move |e| match e {
        BackendError::Disconnected { .. } => e,
        other => noted(
            other,
            &format!("the part was created and is registered as {id}; se_close closes it"),
        ),
    }
}

/// Create a part document, register it at once and switch it to ordered when it starts
/// synchronous. A full registry first drops the documents closed in Solid Edge.
pub(super) fn part_new<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
) -> Result<NewPart, BackendError> {
    if !has_room(reader, registry, |g| g.document_count() >= MAX_DOCUMENTS)? {
        return Err(BackendError::Failed {
            cause: format!(
                "this session already holds {MAX_DOCUMENTS} documents it created or opened; \
                 close one with se_close first"
            ),
        });
    }
    let documents = reader.documents()?;
    let added = reader.act(
        Act::Call,
        documents.into(),
        "Add",
        &[Value::Str(PART_PROG_ID.to_owned())],
        "Documents.Add",
    )?;
    reader.release(documents);
    let doc = object(added, "Documents.Add")?;
    // Registered at once: the document exists now, whatever happens below.
    reader.keep(doc);
    let id = registry.add_doc(doc);
    let target = Target::from(doc);
    let name = reader.string(target, "Name", "Document.Name").map_err(noting(id))?;
    let kind = reader
        .integer(target, "Type", "Document.Type")
        .map_err(noting(id))?
        .map(DocumentKind::from_raw);
    let mode_before =
        reader.integer(target, "ModelingMode", "PartDocument.ModelingMode").map_err(noting(id))?;
    let switched_to_ordered = mode_before == Some(MODE_SYNCHRONOUS);
    if switched_to_ordered {
        reader
            .act(
                Act::Put,
                target,
                "ModelingMode",
                &[Value::Int(MODE_ORDERED)],
                "PartDocument.ModelingMode (put)",
            )
            .map_err(noting(id))?;
    }
    Ok(NewPart { id, name, kind, mode_before, switched_to_ordered })
}

mod added;
mod closed;
mod constrain;
mod cutout;
mod extent;
mod feature;
mod from_to;
mod hole;
mod naming;
mod plane;
mod registry;
mod sketch;
mod suppress;
mod sweep;
mod unfinished;
mod variable;
mod volume;

#[cfg(test)]
pub(super) mod tests;
