// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_plane`: a reference plane parallel to a base plane or to a plane this tool made, at a
//! distance, read back and registered (issue 108).
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 (see `backend/modeling/plane.rs`).
//!
//! - `PartDocument.RefPlanes` (property), `RefPlanes.Count` (property, read before and after
//!   the add), `RefPlanes.Item(index)` (method, 1-based) for a base plane as parent.
//! - `RefPlanes.AddParallelByDistance(parent, distance, side, pivot, pivot origin, local)`
//!   (method): the distance in metres without a sign, the side 2 or 1, the two pivot arguments
//!   left out (sent as missing optional arguments) and `local` false. The last optional
//!   argument, the flipped normal, is not sent at all.
//! - `RefPlane.Name`, `RefPlane.Status`, `RefPlane.Global` (properties) read back. A plane
//!   that does not read global with an OK status is deleted again with `RefPlane.Delete()`
//!   and is not registered.
//! - `RefPlane.Name` put when a name was asked, then read again.
//!
//! The handle of a good plane is kept past the call, in the registry. An error after the add
//! says that the plane is in the document.

use se_com::automation::{Handle, Value};

use super::added::noted;
use super::closed::has_room;
use super::registry::Registry;
use super::{call_object, get_object, integer, object, refusal};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::Needs;
use crate::backend::modeling::plane::{
    MAX_PLANES, PLANE_ADDED, PLANE_MAY_BE_ADDED, PlaneDone, PlaneId, PlaneParent, PlaneSpec,
};

/// The label of the add call.
const ADD: &str = "RefPlanes.AddParallelByDistance";
/// The label of the count of reference planes.
const COUNT: &str = "RefPlanes.Count";
/// `local` as sent: false makes a real plane, in the feature tree, that can be named and
/// deleted (measured: left out or true, a hidden local one).
const LOCAL: bool = false;

/// Where a new plane goes: the collection, its count before, and the kept handle of the
/// parent when that is a made plane.
struct Place {
    planes: Handle,
    count: i64,
    kept: Option<Handle>,
}

/// Add the plane `spec` describes to its registered document, read it back, and register it
/// when it reads as a real plane; one that does not is deleted again. A full registry first
/// drops the documents closed in Solid Edge.
pub(in crate::backend::com) fn plane<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &PlaneSpec,
) -> Result<PlaneDone, BackendError> {
    registry.doc(spec.document, Needs::Part)?;
    if !has_room(reader, registry, |g| g.plane_count() >= MAX_PLANES)? {
        return Err(BackendError::Failed {
            cause: format!("this session already holds {MAX_PLANES} planes"),
        });
    }
    let doc = registry.doc(spec.document, Needs::Part)?;
    let kept = match spec.from {
        PlaneParent::Made(id) => Some(registry.plane(id, spec.document)?.handle),
        PlaneParent::Base(_) => None,
    };
    let planes = get_object(reader, doc, "RefPlanes", "PartDocument.RefPlanes")?;
    let count = integer(&reader.act(Act::Get, planes.into(), "Count", &[], COUNT)?, COUNT)?;
    let made = add(reader, &Place { planes, count, kept }, spec)?;
    let mut done = read_back(reader, (planes, made), count).map_err(after_add)?;
    reader.release(planes);
    if !done.reads_good() {
        done.removal = Some(remove(reader, made)?);
        reader.release(made);
        return Ok(done);
    }
    reader.keep(made);
    let id = registry.add_plane(spec.document, made, spec.base);
    done.id = Some(id);
    if let Some(name) = &spec.name {
        put_name(reader, made, (name.as_str(), &mut done)).map_err(registered(id))?;
    }
    Ok(done)
}

/// Call `AddParallelByDistance` for `spec` at `place`: the new plane. A base plane fetched as
/// parent is released again; a kept one stays with the registry.
fn add<A: Automation>(
    reader: &mut Reader<'_, A>,
    place: &Place,
    spec: &PlaneSpec,
) -> Result<Handle, BackendError> {
    let parent = match (place.kept, spec.from) {
        (Some(kept), _) => kept,
        (None, PlaneParent::Base(number)) => base_plane(reader, place, number)?,
        (None, PlaneParent::Made(id)) => {
            return Err(BackendError::NotFound { what: format!("plane {id}") });
        }
    };
    // The pivot and its origin come before `local`, so they are sent as left out.
    let args = [
        Value::Object(parent),
        Value::Float(spec.distance()),
        Value::Int(spec.side()),
        Value::MISSING,
        Value::MISSING,
        Value::Bool(LOCAL),
    ];
    let answer = reader.act(Act::Call, place.planes.into(), "AddParallelByDistance", &args, ADD);
    if place.kept.is_none() {
        reader.release(parent);
    }
    match answer {
        Err(e @ BackendError::Timeout { .. }) => Err(noted(e, PLANE_MAY_BE_ADDED)),
        other => object(other?, ADD),
    }
}

/// Base reference plane `number` (1-based) of the collection at `place`.
fn base_plane<A: Automation>(
    reader: &mut Reader<'_, A>,
    place: &Place,
    number: u8,
) -> Result<Handle, BackendError> {
    let index = i64::from(number);
    if index > place.count {
        return Err(BackendError::NotFound {
            what: format!("reference plane {index} (the document has {})", place.count),
        });
    }
    call_object(reader, place.planes, "Item", &[Value::Int(index)], "RefPlanes.Item")
}

/// What the new plane `made` reads back, and the count of `planes` after the add.
fn read_back<A: Automation>(
    reader: &mut Reader<'_, A>,
    (planes, made): (Handle, Handle),
    count_before: i64,
) -> Result<PlaneDone, BackendError> {
    let made_name = reader.string(made.into(), "Name", "RefPlane.Name")?;
    let status = reader.integer(made.into(), "Status", "RefPlane.Status")?;
    let global = reader.boolean(made.into(), "Global", "RefPlane.Global")?;
    let count_after = reader.integer(planes.into(), "Count", COUNT)?;
    Ok(PlaneDone {
        id: None,
        name: made_name.clone(),
        made_name,
        name_refused: None,
        status,
        global,
        count_before: Some(count_before),
        count_after,
        removal: None,
    })
}

/// Delete the plane `made`, which read back wrong: `Ok` when it is gone, else why not. Only a
/// lost connection fails the call.
fn remove<A: Automation>(
    reader: &mut Reader<'_, A>,
    made: Handle,
) -> Result<Result<(), String>, BackendError> {
    match reader.act(Act::Call, made.into(), "Delete", &[], "RefPlane.Delete") {
        Ok(_) => Ok(Ok(())),
        Err(e @ BackendError::Disconnected { .. }) => Err(e),
        Err(BackendError::Failed { cause }) => Ok(Err(cause)),
        Err(other) => Ok(Err(other.to_string().trim_end_matches('.').to_owned())),
    }
}

/// Put `name` on the plane `made` and read it again into `done`. A refusal of the put is
/// recorded and the plane keeps its name.
fn put_name<A: Automation>(
    reader: &mut Reader<'_, A>,
    made: Handle,
    (name, done): (&str, &mut PlaneDone),
) -> Result<(), BackendError> {
    let value = [Value::Str(name.to_owned())];
    if let Err(e) = reader.act(Act::Put, made.into(), "Name", &value, "RefPlane.Name (put)") {
        done.name_refused = Some(refusal(e)?);
        return Ok(());
    }
    done.name = reader.string(made.into(), "Name", "RefPlane.Name")?;
    Ok(())
}

/// `error` of a read after the add, with the note that the plane is in the document. A lost
/// connection passes unchanged: the registry is cleared then.
fn after_add(error: BackendError) -> BackendError {
    match error {
        BackendError::Disconnected { .. } => error,
        other => noted(other, PLANE_ADDED),
    }
}

/// Adds a failed step's note that the plane exists and is registered as `id`. A lost
/// connection passes unchanged.
fn registered(id: PlaneId) -> impl Fn(BackendError) -> BackendError {
    move |e| match e {
        BackendError::Disconnected { .. } => e,
        other => noted(other, &format!("the plane was added and is registered as {id}")),
    }
}
