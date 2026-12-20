// SPDX-License-Identifier: MIT OR Apache-2.0
//! From/to extrusions and holes (issue 108): the two planes of an `Extent::FromTo` or a
//! `HoleExtent::FromTo` as objects for the add call. The add itself and the check after it
//! are those of `extent`, and for a hole those of `hole`.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 in a scratch part.
//!
//! - `ExtrudedProtrusions.AddFromTo(profile, profile side, from plane, to plane)` and
//!   `ExtrudedCutouts.AddFromTo(profile, profile side, from plane, to plane)` (methods): the
//!   profile side the other adds send, then two `RefPlane` objects, in either order. There is
//!   no side of the profile plane. Each answers the new feature, whose `ExtentType` reads 15.
//!   `Holes.AddFromTo(profile, from plane, to plane, hole data)` takes the same two planes,
//!   with no profile side and the hole data last (see `hole`).
//! - `PartDocument.RefPlanes` (property), `RefPlanes.Count` (property) and
//!   `RefPlanes.Item(index)` (method, 1-based) for a base plane, as `se_plane` gets a parent.
//!   A plane `se_plane` made is the handle the registry keeps.
//!
//! A base plane fetched here is released after the add; a made plane stays with the registry.

use se_com::automation::{Handle, Value};

use super::feature::PROFILE_SIDE;
use super::registry::Registry;
use super::{call_object, get_object, integer};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::plane::PlaneParent;
use crate::backend::modeling::{DocId, Needs};

/// The label of the count of reference planes.
const COUNT: &str = "RefPlanes.Count";

/// The two planes of a from/to extrusion, and the handles fetched for them.
pub(super) struct Planes {
    /// The plane the feature starts from.
    from: Handle,
    /// The plane it ends at.
    to: Handle,
    /// Each plane's handle when it is a base plane fetched here, released by
    /// [`Planes::release`].
    fetched: [Option<Handle>; 2],
}

impl Planes {
    /// The arguments of `AddFromTo` for `profile`: the profile, its side, the two planes.
    pub(super) fn arguments(&self, profile: Handle) -> Vec<Value> {
        vec![
            Value::Object(profile),
            Value::Int(PROFILE_SIDE),
            Value::Object(self.from),
            Value::Object(self.to),
        ]
    }

    /// The arguments of `Holes.AddFromTo` for `profile` and the hole data `data`: the profile,
    /// the two planes, then the hole data. A hole takes no profile side.
    pub(super) fn hole_arguments(&self, profile: Handle, data: Handle) -> Vec<Value> {
        vec![
            Value::Object(profile),
            Value::Object(self.from),
            Value::Object(self.to),
            Value::Object(data),
        ]
    }

    /// Release the base planes fetched; a made plane stays with the registry.
    pub(super) fn release<A: Automation>(self, reader: &mut Reader<'_, A>) {
        for handle in self.fetched.into_iter().flatten() {
            reader.release(handle);
        }
    }
}

/// The planes `from` and `to` of `document` as objects: a made plane from the registry (it
/// must belong to `document`), a base plane fetched from the document.
pub(super) fn planes<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    (document, from, to): (DocId, PlaneParent, PlaneParent),
) -> Result<Planes, BackendError> {
    let (from, from_fetched) = plane(reader, registry, (document, from))?;
    let (to, to_fetched) = plane(reader, registry, (document, to))?;
    Ok(Planes { from, to, fetched: [from_fetched, to_fetched] })
}

/// The plane `parent` of `document`, and the same handle again when it was fetched here.
fn plane<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    (document, parent): (DocId, PlaneParent),
) -> Result<(Handle, Option<Handle>), BackendError> {
    match parent {
        PlaneParent::Made(id) => Ok((registry.plane(id, document)?.handle, None)),
        PlaneParent::Base(number) => {
            let doc = registry.doc(document, Needs::Part)?;
            let fetched = base_plane(reader, doc, number)?;
            Ok((fetched, Some(fetched)))
        }
    }
}

/// Base reference plane `number` (1-based) of the part `doc`.
fn base_plane<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    number: u8,
) -> Result<Handle, BackendError> {
    let planes = get_object(reader, doc, "RefPlanes", "PartDocument.RefPlanes")?;
    let count = integer(&reader.act(Act::Get, planes.into(), "Count", &[], COUNT)?, COUNT)?;
    let index = i64::from(number);
    if index > count {
        reader.release(planes);
        return Err(BackendError::NotFound {
            what: format!("reference plane {index} (the document has {count})"),
        });
    }
    let plane = call_object(reader, planes, "Item", &[Value::Int(index)], "RefPlanes.Item");
    reader.release(planes);
    plane
}
