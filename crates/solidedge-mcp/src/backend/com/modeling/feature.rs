// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_extrude` and `se_revolve`: a finite protrusion from a registered sketch, then the
//! feature list and the body re-read. The steps around the add ([`open_part`],
//! [`add_to_model`], [`finish`]) are shared with the cutouts. An error of the add call or of a
//! step after it says whether the feature is in the model (see `added`). A through-all,
//! through-next or from/to extrusion is added and checked in `extent`.

use se_com::automation::{Handle, Value};

use super::added::{after_add, sent};
use super::extent::protrusion;
use super::registry::Registry;
use super::volume::body_facts;
use super::{call_object, get_object, integer, refusal};
use crate::backend::BackendError;
use crate::backend::com::features::feature_info;
use crate::backend::com::properties::{count, item};
use crate::backend::com::{Act, Automation, Object, Reader, view};
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{
    DocId, Extent, ExtrudeSpec, FeatureDone, Needs, RevolveSpec, Side, SketchId,
};

/// The profile side `AddFinite` gets (`igLeft`, as in the SDK's samples).
pub(super) const PROFILE_SIDE: i64 = 1;

/// The feature to add.
#[derive(Clone, Copy)]
enum Feature<'a> {
    Extrude(&'a ExtrudeSpec),
    Revolve(&'a RevolveSpec),
}

/// The finite feature to add: an extrusion's side and distance, or a revolve with its axis.
#[derive(Clone, Copy)]
enum Shape<'a> {
    Extrude(Side, f64),
    Revolve(&'a RevolveSpec, Handle),
}

/// An extruded protrusion from a registered sketch: finite, through all, through next, or
/// from and to.
pub(in crate::backend::com) fn extrude<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &ExtrudeSpec,
) -> Result<FeatureDone, BackendError> {
    add_feature(reader, registry, spec.document, spec.sketch, &Feature::Extrude(spec))
}

/// A finite revolved protrusion from a registered sketch with an axis.
pub(in crate::backend::com) fn revolve<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &RevolveSpec,
) -> Result<FeatureDone, BackendError> {
    add_feature(reader, registry, spec.document, spec.sketch, &Feature::Revolve(spec))
}

fn add_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    document: DocId,
    sketch: SketchId,
    feature: &Feature<'_>,
) -> Result<FeatureDone, BackendError> {
    let doc = registry.doc(document, Needs::Part)?;
    let entry = registry.sketch(sketch, document)?;
    let shape = match (*feature, entry.axis) {
        (Feature::Extrude(s), _) => match s.extent {
            Extent::Finite(distance) => Shape::Extrude(s.side, distance),
            Extent::ThroughAll | Extent::ThroughNext | Extent::FromTo { .. } => {
                return protrusion(reader, registry, s);
            }
        },
        (Feature::Revolve(s), Some(axis)) => Shape::Revolve(s, axis),
        (Feature::Revolve(_), None) => {
            return Err(BackendError::NotFound {
                what: format!("an axis of revolution in {sketch} (give `axis` to se_sketch)"),
            });
        }
    };
    let (part, existing) = open_part(reader, doc)?;
    let method = if existing == 0 {
        first_feature(reader, part.models, entry.profile, shape)?
    } else {
        let call = later_feature(entry.profile, shape);
        add_to_model(reader, part.models, &call)?;
        call.method
    };
    finish(reader, part, entry.profile, method)
}

/// The first feature of a part: `Models.AddFinite...Protrusion` creates its model.
fn first_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    models: Handle,
    profile: Handle,
    shape: Shape<'_>,
) -> Result<&'static str, BackendError> {
    let profiles = Value::ObjectArray(vec![profile]);
    let (method, args) = match shape {
        Shape::Extrude(side, distance) => (
            "Models.AddFiniteExtrudedProtrusion",
            vec![Value::Int(1), profiles, Value::Int(side.constant()), Value::Float(distance)],
        ),
        Shape::Revolve(s, axis) => (
            "Models.AddFiniteRevolvedProtrusion",
            vec![
                Value::Int(1),
                profiles,
                Value::Object(axis),
                Value::Int(s.side.constant()),
                Value::Float(s.angle),
            ],
        ),
    };
    let member = method.trim_start_matches("Models.");
    let model = sent(reader.act(Act::Call, models.into(), member, &args, method))?;
    if let Value::Object(h) = model {
        reader.release(h);
    }
    Ok(method)
}

/// A later protrusion: through the first model's protrusion collection.
fn later_feature(profile: Handle, shape: Shape<'_>) -> ModelCall {
    let profile = Value::Object(profile);
    match shape {
        Shape::Extrude(side, distance) => ModelCall {
            collection: "ExtrudedProtrusions",
            member: "AddFinite",
            method: "ExtrudedProtrusions.AddFinite",
            args: vec![
                profile,
                Value::Int(PROFILE_SIDE),
                Value::Int(side.constant()),
                Value::Float(distance),
            ],
        },
        Shape::Revolve(s, axis) => ModelCall {
            collection: "RevolvedProtrusions",
            member: "AddFinite",
            method: "RevolvedProtrusions.AddFinite",
            args: vec![
                profile,
                Value::Object(axis),
                Value::Int(PROFILE_SIDE),
                Value::Int(s.side.constant()),
                Value::Float(s.angle),
            ],
        },
    }
}

/// A part's `Models` collection and the ordered feature list's length before a change.
pub(super) struct Part {
    /// The document.
    pub(super) doc: Handle,
    /// `PartDocument.Models`, released by [`finish`].
    pub(super) models: Handle,
    /// The number of entries of the feature list.
    pub(super) before: Option<usize>,
}

/// Read the feature list's length and get `Models`; also how many models there are (none
/// before the first feature).
pub(super) fn open_part<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<(Part, i64), BackendError> {
    let before = feature_count(reader, doc)?;
    let models = get_object(reader, doc, "Models", "PartDocument.Models")?;
    let existing = integer(
        &reader.act(Act::Get, models.into(), "Count", &[], "Models.Count")?,
        "Models.Count",
    )?;
    Ok((Part { doc, models, before }, existing))
}

/// A feature added through the first model: `Models.Item(1).<collection>.<member>(args)`.
pub(super) struct ModelCall {
    /// The model's feature collection, e.g. `ExtrudedCutouts`.
    pub(super) collection: &'static str,
    /// Its method, e.g. `AddFinite`.
    pub(super) member: &'static str,
    /// Both, for the report and errors, e.g. `ExtrudedCutouts.AddFinite`.
    pub(super) method: &'static str,
    /// The arguments.
    pub(super) args: Vec<Value>,
}

/// Run `call` on the first model. Only the add itself changes the model: the lookups before it
/// fail with nothing changed.
pub(super) fn add_to_model<A: Automation>(
    reader: &mut Reader<'_, A>,
    models: Handle,
    call: &ModelCall,
) -> Result<(), BackendError> {
    if let Some(feature) = added_to_model(reader, models, call)? {
        reader.release(feature);
    }
    Ok(())
}

/// As [`add_to_model`], and the feature the add answered, for the caller to read and release;
/// `None` when it answered no object.
pub(super) fn added_to_model<A: Automation>(
    reader: &mut Reader<'_, A>,
    models: Handle,
    call: &ModelCall,
) -> Result<Option<Handle>, BackendError> {
    let model = call_object(reader, models, "Item", &[Value::Int(1)], "Models.Item")?;
    let collection = call.collection;
    let features = get_object(reader, model, collection, &format!("Model.{collection}"))?;
    reader.release(model);
    let added = sent(reader.act(Act::Call, features.into(), call.member, &call.args, call.method))?;
    reader.release(features);
    Ok(match added {
        Value::Object(feature) => Some(feature),
        _ => None,
    })
}

/// After a feature was added: hide its profile, frame the window, re-read the feature list and
/// the body, and release `Models`. Every error says that the feature was added.
pub(super) fn finish<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: Part,
    profile: Handle,
    method: &'static str,
) -> Result<FeatureDone, BackendError> {
    reread(reader, part, profile, method).map_err(after_add)
}

/// The steps of [`finish`], with their plain errors.
fn reread<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: Part,
    profile: Handle,
    method: &'static str,
) -> Result<FeatureDone, BackendError> {
    // The feature keeps its own profile; hidden, its dimensions no longer cover the part.
    if let Err(e) = reader.act(
        Act::Put,
        profile.into(),
        "Visible",
        &[Value::Bool(false)],
        "Profile.Visible (put)",
    ) {
        refusal(e)?;
    }
    view::frame(reader, part.doc)?;
    let (after, last) = last_feature(reader, part.doc)?;
    let facts = body_facts(reader, part.models)?;
    reader.release(part.models);
    Ok(FeatureDone {
        method,
        before: part.before,
        after,
        feature: last,
        extent_type: None,
        volume: facts.volume.volume,
        volume_accuracy: facts.volume.accuracy,
        shells: facts.shells,
    })
}

/// The number of entries of the ordered feature list.
fn feature_count<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<Option<usize>, BackendError> {
    match reader.object(doc.into(), "DesignEdgebarFeatures", "Document.DesignEdgebarFeatures")? {
        Object::Some(features) => {
            let n = count(reader, features, "EdgebarFeatures.Count")?;
            reader.release(features);
            Ok(n)
        }
        Object::Nothing | Object::Unknown => Ok(None),
    }
}

/// The number of entries of the ordered feature list and its last entry.
fn last_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<(Option<usize>, Option<FeatureInfo>), BackendError> {
    let Object::Some(features) =
        reader.object(doc.into(), "DesignEdgebarFeatures", "Document.DesignEdgebarFeatures")?
    else {
        return Ok((None, None));
    };
    let total = count(reader, features, "EdgebarFeatures.Count")?;
    let last = match total.and_then(|n| n.checked_sub(1)) {
        Some(position) => match item(reader, features, position, "EdgebarFeatures.Item")? {
            Some(feature) => {
                let info = feature_info(reader, feature, position)?;
                reader.release(feature);
                Some(info)
            }
            None => None,
        },
        None => None,
    };
    reader.release(features);
    Ok((total, last))
}
