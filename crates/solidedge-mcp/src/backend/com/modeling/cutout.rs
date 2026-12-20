// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_cut_extrude` and `se_cut_revolve`: a cutout from a registered sketch into the part's
//! body, with the body's volume read before and after.
//!
//! Members used (measured on Solid Edge 2026 in a scratch part): `Models.Item(1)` (the model),
//! `Model.ExtrudedCutouts` and `Model.RevolvedCutouts` (properties),
//! `ExtrudedCutouts.AddFinite(profile, profile side, plane side, depth)`,
//! `ExtrudedCutouts.AddThroughAll(profile, profile side, plane side)`,
//! `ExtrudedCutouts.AddThroughNext(profile, profile side, plane side)`,
//! `ExtrudedCutouts.AddFromTo(profile, profile side, from plane, to plane)` (see `from_to`) and
//! `RevolvedCutouts.AddFinite(profile, axis, profile side, plane side, angle)` (methods). Each
//! takes one profile object, not an array; profile side 1 cuts the inside of a closed profile.
//! A finite cut that misses the body is added anyway with a failed status, so nothing here
//! decides whether it cut: the caller compares the volumes. A through-all, through-next or
//! from/to cut is checked after its add, and deleted again when it failed (see `extent`).

use se_com::automation::{Handle, Value};

use super::extent::{CUTOUT, Through, add_through};
use super::feature::{ModelCall, PROFILE_SIDE, add_to_model, finish, open_part};
use super::from_to::{self, Planes};
use super::registry::Registry;
use super::volume::body_facts;
use crate::backend::BackendError;
use crate::backend::com::{Automation, Reader};
use crate::backend::modeling::{
    CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec, DocId, Extent, Needs, Side,
};

/// A cutout to add: the call, and for a through-all, through-next or from/to one its extent
/// and side, so it is checked after the add.
struct Cut {
    /// The add call.
    call: ModelCall,
    /// The extent and side of a through-all, through-next or from/to cut.
    through: Option<(Extent, Side)>,
}

/// An extruded cutout: finite, through all, through next, or from and to.
pub(in crate::backend::com) fn cut_extrude<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &CutExtrudeSpec,
) -> Result<CutDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let entry = registry.sketch(spec.sketch, spec.document)?;
    let (call, planes) = extrude_call(reader, registry, (spec, entry.profile))?;
    let through = spec.extent.words().map(|_| (spec.extent, spec.side));
    let done = cut(reader, spec.document, (doc, entry.profile), &Cut { call, through });
    if let Some(planes) = planes {
        planes.release(reader);
    }
    done
}

/// The add call of the extruded cutout `spec` from `profile`, with the planes fetched for a
/// from/to one, for the caller to release after the call.
fn extrude_call<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    (spec, profile): (&CutExtrudeSpec, Handle),
) -> Result<(ModelCall, Option<Planes>), BackendError> {
    let profile_value = Value::Object(profile);
    let (side, plane_side) = (Value::Int(PROFILE_SIDE), Value::Int(spec.side.constant()));
    let (member, method, args, planes) = match spec.extent {
        CutExtent::Finite(depth) => (
            "AddFinite",
            "ExtrudedCutouts.AddFinite",
            vec![profile_value, side, plane_side, Value::Float(depth)],
            None,
        ),
        CutExtent::ThroughAll => {
            let args = vec![profile_value, side, plane_side];
            ("AddThroughAll", "ExtrudedCutouts.AddThroughAll", args, None)
        }
        CutExtent::ThroughNext => {
            let args = vec![profile_value, side, plane_side];
            ("AddThroughNext", "ExtrudedCutouts.AddThroughNext", args, None)
        }
        CutExtent::FromTo { from, to } => {
            let planes = from_to::planes(reader, registry, (spec.document, from, to))?;
            let args = planes.arguments(profile);
            ("AddFromTo", "ExtrudedCutouts.AddFromTo", args, Some(planes))
        }
    };
    Ok((ModelCall { collection: "ExtrudedCutouts", member, method, args }, planes))
}

/// A finite revolved cutout about the sketch's axis.
pub(in crate::backend::com) fn cut_revolve<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &CutRevolveSpec,
) -> Result<CutDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let entry = registry.sketch(spec.sketch, spec.document)?;
    let Some(axis) = entry.axis else {
        return Err(BackendError::NotFound {
            what: format!("an axis of revolution in {} (give `axis` to se_sketch)", spec.sketch),
        });
    };
    let call = ModelCall {
        collection: "RevolvedCutouts",
        member: "AddFinite",
        method: "RevolvedCutouts.AddFinite",
        args: vec![
            Value::Object(entry.profile),
            Value::Object(axis),
            Value::Int(PROFILE_SIDE),
            Value::Int(spec.side.constant()),
            Value::Float(spec.angle),
        ],
    };
    cut(reader, spec.document, (doc, entry.profile), &Cut { call, through: None })
}

/// Refuse a part without a body, read its volume, add the cut and re-read everything. A
/// through-all, through-next or from/to cut that failed is deleted again and is an error.
fn cut<A: Automation>(
    reader: &mut Reader<'_, A>,
    document: DocId,
    (doc, profile): (Handle, Handle),
    asked: &Cut,
) -> Result<CutDone, BackendError> {
    let (part, existing) = open_part(reader, doc)?;
    // Nothing to cut yet: refused before anything changes.
    if existing == 0 {
        reader.release(part.models);
        return Err(no_body(document));
    }
    let before = body_facts(reader, part.models)?.volume;
    if before.volume.is_some_and(|v| v <= 0.0) {
        reader.release(part.models);
        return Err(no_body(document));
    }
    let feature = match asked.through {
        Some((extent, side)) => {
            let ask = Through { made: &CUTOUT, extent, side, profile, before };
            add_through(reader, part, &asked.call, &ask)?
        }
        None => {
            add_to_model(reader, part.models, &asked.call)?;
            finish(reader, part, profile, asked.call.method)?
        }
    };
    Ok(CutDone { volume_before: before.volume, before_accuracy: before.accuracy, feature })
}

fn no_body(document: DocId) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "a body to cut in {document} (it has no solid yet; make one with se_extrude or \
             se_revolve first)"
        ),
    }
}
