// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_cut_extrude` and `se_cut_revolve`: a cutout from a registered sketch into the part's
//! body, with the body's volume read before and after.
//!
//! Members used (measured on Solid Edge 2026 in a scratch part): `Models.Item(1)` (the model),
//! `Model.ExtrudedCutouts` and `Model.RevolvedCutouts` (properties),
//! `ExtrudedCutouts.AddFinite(profile, profile side, plane side, depth)`,
//! `ExtrudedCutouts.AddThroughAll(profile, profile side, plane side)`,
//! `ExtrudedCutouts.AddThroughNext(profile, profile side, plane side)` and
//! `RevolvedCutouts.AddFinite(profile, axis, profile side, plane side, angle)` (methods). Each
//! takes one profile object, not an array; profile side 1 cuts the inside of a closed profile.
//! A finite cut that misses the body is added anyway with a failed status, so nothing here
//! decides whether it cut: the caller compares the volumes. A through-all or through-next cut
//! is checked after its add, and deleted again when it failed (see `extent`).

use se_com::automation::{Handle, Value};

use super::extent::{CUTOUT, Through, add_through};
use super::feature::{ModelCall, PROFILE_SIDE, add_to_model, finish, open_part};
use super::registry::Registry;
use super::volume::body_facts;
use crate::backend::BackendError;
use crate::backend::com::{Automation, Reader};
use crate::backend::modeling::{
    CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec, DocId, Extent, Needs, Side,
};

/// A cutout to add: the call, and for a through-all or through-next one its extent and side,
/// so it is checked after the add.
struct Cut {
    /// The add call.
    call: ModelCall,
    /// The extent and side of a through-all or through-next cut.
    through: Option<(Extent, Side)>,
}

/// An extruded cutout: finite, through all or through next.
pub(in crate::backend::com) fn cut_extrude<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &CutExtrudeSpec,
) -> Result<CutDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let entry = registry.sketch(spec.sketch, spec.document)?;
    let profile = Value::Object(entry.profile);
    let (side, plane_side) = (Value::Int(PROFILE_SIDE), Value::Int(spec.side.constant()));
    let (member, method, args) = match spec.extent {
        CutExtent::Finite(depth) => (
            "AddFinite",
            "ExtrudedCutouts.AddFinite",
            vec![profile, side, plane_side, Value::Float(depth)],
        ),
        CutExtent::ThroughAll => {
            ("AddThroughAll", "ExtrudedCutouts.AddThroughAll", vec![profile, side, plane_side])
        }
        CutExtent::ThroughNext => {
            ("AddThroughNext", "ExtrudedCutouts.AddThroughNext", vec![profile, side, plane_side])
        }
    };
    let call = ModelCall { collection: "ExtrudedCutouts", member, method, args };
    let through = spec.extent.words().map(|_| (spec.extent, spec.side));
    cut(reader, spec.document, (doc, entry.profile), &Cut { call, through })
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
/// through-all or through-next cut that failed is deleted again and is an error.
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
