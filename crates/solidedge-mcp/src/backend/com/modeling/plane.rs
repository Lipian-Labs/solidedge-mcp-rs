// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_plane`: a reference plane parallel to a base plane or to a plane this tool made, at a
//! distance, or at an angle to one about its line with a second plane; read back and
//! registered (issue 108).
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 (see `backend/modeling/plane.rs` and its `angle`).
//!
//! - `PartDocument.RefPlanes` (property), `RefPlanes.Count` (property, read before and after
//!   the add), `RefPlanes.Item(index)` (method, 1-based) for a base plane as parent or pivot.
//! - `RefPlanes.AddParallelByDistance(parent, distance, side, pivot, pivot origin, local)`
//!   (method): the distance in metres without a sign, the side 2 or 1, the two pivot arguments
//!   left out (sent as missing optional arguments) and `local` false. The last optional
//!   argument, the flipped normal, is not sent at all.
//! - `RefPlanes.AddAngularByAngle(parent, angle, side, pivot, pivot origin, local)` (method):
//!   the angle in radians without a sign, the side 2 or 1, the pivot plane, the pivot origin
//!   (required) and `local` false, as for the parallel add.
//! - `RefPlane.Name`, `RefPlane.Status`, `RefPlane.Global` (properties) read back. A plane
//!   that does not read global with an OK status is deleted again with `RefPlane.Delete()`
//!   and is not registered.
//! - `RefPlane.Name` put when a name was asked, then read again.
//! - `RefPlane.GetNormal(out normal)` (method) on a good angled plane, as the last step: an
//!   array of three `VT_R8` by reference, the unit normal in part coordinates, so the caller
//!   can check the side. A refusal, a busy answer or a timeout leaves it unknown: the plane
//!   is added, registered and named by then, and a second call would add a second plane.
//!
//! The handle of a good plane is kept past the call, in the registry. An error after the add
//! says that the plane is in the document.

use se_com::automation::{Argument, ByRef, ByRefElement, ByRefKind, Handle, Target, Value};

use super::added::noted;
use super::closed::has_room;
use super::registry::Registry;
use super::{call_object, get_object, integer, object, refusal};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader, degrades, fatal};
use crate::backend::modeling::plane::{
    MAX_PLANES, PLANE_ADDED, PLANE_MAY_BE_ADDED, PlaneDone, PlaneId, PlaneParent, PlanePlacement,
    PlaneSpec,
};
use crate::backend::modeling::{DocId, Needs};

/// The label of the parallel add.
const ADD: &str = "RefPlanes.AddParallelByDistance";
/// The label of the angled add.
const ADD_ANGULAR: &str = "RefPlanes.AddAngularByAngle";
/// The label of the count of reference planes.
const COUNT: &str = "RefPlanes.Count";
/// The label of the read of an angled plane's normal.
const NORMAL: &str = "RefPlane.GetNormal";
/// `local` as sent: false makes a real plane, in the feature tree, that can be named and
/// deleted (measured: left out or true, a hidden local one).
const LOCAL: bool = false;
/// `pivot origin` of the angled add, as sent. It is required (measured: left out, the call
/// raises "a required parameter was omitted"), and with a plane as pivot every value 1 to 6
/// gives the same plane (measured), so this value does not matter.
const PIVOT_ORIGIN: i64 = 4;

/// A plane of the request: the kept handle of a made plane, or a base plane to fetch.
#[derive(Debug, Clone, Copy)]
enum Source {
    /// A plane `se_plane` made; the handle stays with the registry.
    Kept(Handle),
    /// Base reference plane 1 to 3, fetched for the add and released after it.
    Base(u8),
}

/// Where a new plane goes: the collection, its count before, the parent, and the pivot of an
/// angled plane.
struct Place {
    planes: Handle,
    count: i64,
    parent: Source,
    pivot: Option<Source>,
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
    let (parent, pivot) = sources(registry, spec)?;
    let planes = get_object(reader, doc, "RefPlanes", "PartDocument.RefPlanes")?;
    let count = integer(&reader.act(Act::Get, planes.into(), "Count", &[], COUNT)?, COUNT)?;
    let made = add(reader, &Place { planes, count, parent, pivot }, spec)?;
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
    // Last, and only a check for the caller: the plane is complete without it.
    if spec.is_angled() {
        done.normal = normal(reader, made)?;
    }
    Ok(done)
}

/// The parent of `spec` and the pivot of an angled one, each a made plane's kept handle (it
/// must belong to the document) or a base plane to fetch.
fn sources(
    registry: &Registry,
    spec: &PlaneSpec,
) -> Result<(Source, Option<Source>), BackendError> {
    let parent = source(registry, (spec.document, spec.from))?;
    let pivot = match spec.place {
        PlanePlacement::Angle { pivot, .. } => Some(source(registry, (spec.document, pivot))?),
        PlanePlacement::Offset { .. } => None,
    };
    Ok((parent, pivot))
}

/// The plane `named` of `document` as a [`Source`].
fn source(
    registry: &Registry,
    (document, named): (DocId, PlaneParent),
) -> Result<Source, BackendError> {
    match named {
        PlaneParent::Made(id) => Ok(Source::Kept(registry.plane(id, document)?.handle)),
        PlaneParent::Base(number) => Ok(Source::Base(number)),
    }
}

/// Call the add of `spec` at `place`: the new plane. The base planes fetched for it are
/// released again; a kept one stays with the registry.
fn add<A: Automation>(
    reader: &mut Reader<'_, A>,
    place: &Place,
    spec: &PlaneSpec,
) -> Result<Handle, BackendError> {
    let (parent, parent_fetched) = fetch(reader, place, place.parent)?;
    let pivot = match place.pivot.map(|p| fetch(reader, place, p)).transpose() {
        Ok(pivot) => pivot,
        Err(e) => {
            release(reader, parent_fetched);
            return Err(e);
        }
    };
    let (member, label, args) = arguments(spec, parent, pivot.map(|(handle, _)| handle));
    let answer = reader.act(Act::Call, place.planes.into(), member, &args, label);
    release(reader, parent_fetched);
    release(reader, pivot.and_then(|(_, fetched)| fetched));
    match answer {
        Err(e @ BackendError::Timeout { .. }) => Err(noted(e, PLANE_MAY_BE_ADDED)),
        other => object(other?, label),
    }
}

/// The member, its label and the arguments of the add of `spec` on `parent`: the angled add
/// when there is a `pivot`, else the parallel one.
fn arguments(
    spec: &PlaneSpec,
    parent: Handle,
    pivot: Option<Handle>,
) -> (&'static str, &'static str, Vec<Value>) {
    let mut args =
        vec![Value::Object(parent), Value::Float(spec.amount()), Value::Int(spec.side())];
    match pivot {
        Some(pivot) => {
            args.extend([Value::Object(pivot), Value::Int(PIVOT_ORIGIN), Value::Bool(LOCAL)]);
            ("AddAngularByAngle", ADD_ANGULAR, args)
        }
        None => {
            // The pivot and its origin come before `local`, so they are sent as left out.
            args.extend([Value::MISSING, Value::MISSING, Value::Bool(LOCAL)]);
            ("AddParallelByDistance", ADD, args)
        }
    }
}

/// The plane `source` stands for, and the same handle again when it was fetched here.
fn fetch<A: Automation>(
    reader: &mut Reader<'_, A>,
    place: &Place,
    source: Source,
) -> Result<(Handle, Option<Handle>), BackendError> {
    match source {
        Source::Kept(kept) => Ok((kept, None)),
        Source::Base(number) => base_plane(reader, place, number).map(|h| (h, Some(h))),
    }
}

/// Release `fetched`, a base plane fetched for the add, when there is one.
fn release<A: Automation>(reader: &mut Reader<'_, A>, fetched: Option<Handle>) {
    if let Some(handle) = fetched {
        reader.release(handle);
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
        normal: None,
    })
}

/// `RefPlane.GetNormal` of the plane `made`: its unit normal; `None` when it was refused,
/// not answered in time or not answered as three numbers. Only a lost connection fails.
fn normal<A: Automation>(
    reader: &mut Reader<'_, A>,
    made: Handle,
) -> Result<Option<[f64; 3]>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    let kind = ByRefKind { element: ByRefElement::F64, array: true };
    let args = [Argument::ByRef(ByRef { kind, start: None })];
    match reader.auto.call_by_ref(Target::from(made), "GetNormal", &args) {
        Ok(answer) => {
            // Nothing here answers objects; any that came are released with the reader.
            reader.track(&answer.value);
            answer.outputs.iter().for_each(|o| reader.track(o));
            Ok(three_numbers(answer.outputs.first()))
        }
        Err(e) if degrades(&e) => Ok(None),
        Err(e) => match fatal(e, NORMAL) {
            lost @ BackendError::Disconnected { .. } => Err(lost),
            _ => Ok(None),
        },
    }
}

/// An output that is an array of exactly three numbers.
fn three_numbers(output: Option<&Value>) -> Option<[f64; 3]> {
    let Some(Value::Array(items)) = output else { return None };
    let numbers: Option<Vec<f64>> = items
        .iter()
        .map(|v| match v {
            Value::Float(f) => Some(*f),
            _ => None,
        })
        .collect();
    numbers.and_then(|n| <[f64; 3]>::try_from(n).ok())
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
