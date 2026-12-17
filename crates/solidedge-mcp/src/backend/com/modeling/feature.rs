// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_extrude` and `se_revolve`: a finite protrusion from a registered sketch, then the
//! feature list and the body re-read.

use se_com::automation::{Handle, Value};

use super::registry::Registry;
use super::{call_object, get_object, integer, refusal};
use crate::backend::BackendError;
use crate::backend::com::features::feature_info;
use crate::backend::com::properties::{count, item};
use crate::backend::com::{Act, Automation, Object, Reader, view};
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{DocId, ExtrudeSpec, FeatureDone, RevolveSpec, SketchId};

/// The profile side `AddFinite` gets (`igLeft`, as in the SDK's samples).
const PROFILE_SIDE: i64 = 1;

/// The feature to add.
enum Feature<'a> {
    Extrude(&'a ExtrudeSpec),
    Revolve(&'a RevolveSpec),
}

/// A finite extruded protrusion from a registered sketch.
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
    let doc = registry.doc(document)?;
    let entry = registry.sketch(sketch, document)?;
    let axis = match (feature, entry.axis) {
        (Feature::Revolve(_), None) => {
            return Err(BackendError::NotFound {
                what: format!("an axis of revolution in {sketch} (give `axis` to se_sketch)"),
            });
        }
        (_, axis) => axis,
    };
    let before = feature_count(reader, doc)?;
    let models = get_object(reader, doc, "Models", "PartDocument.Models")?;
    let existing = integer(
        &reader.act(Act::Get, models.into(), "Count", &[], "Models.Count")?,
        "Models.Count",
    )?;
    let profile = Value::Object(entry.profile);
    let method = if existing == 0 {
        let profiles = Value::ObjectArray(vec![entry.profile]);
        let (method, args) = match (feature, axis) {
            (Feature::Extrude(s), _) => (
                "Models.AddFiniteExtrudedProtrusion",
                vec![
                    Value::Int(1),
                    profiles,
                    Value::Int(s.side.constant()),
                    Value::Float(s.distance),
                ],
            ),
            (Feature::Revolve(s), Some(axis)) => (
                "Models.AddFiniteRevolvedProtrusion",
                vec![
                    Value::Int(1),
                    profiles,
                    Value::Object(axis),
                    Value::Int(s.side.constant()),
                    Value::Float(s.angle),
                ],
            ),
            (Feature::Revolve(_), None) => return Err(missing_axis(sketch)),
        };
        let member = method.trim_start_matches("Models.");
        let model = reader.act(Act::Call, models.into(), member, &args, method)?;
        if let Value::Object(h) = model {
            reader.release(h);
        }
        method
    } else {
        let model = call_object(reader, models, "Item", &[Value::Int(1)], "Models.Item")?;
        let (collection, method, args) = match (feature, axis) {
            (Feature::Extrude(s), _) => (
                "ExtrudedProtrusions",
                "ExtrudedProtrusions.AddFinite",
                vec![
                    profile,
                    Value::Int(PROFILE_SIDE),
                    Value::Int(s.side.constant()),
                    Value::Float(s.distance),
                ],
            ),
            (Feature::Revolve(s), Some(axis)) => (
                "RevolvedProtrusions",
                "RevolvedProtrusions.AddFinite",
                vec![
                    profile,
                    Value::Object(axis),
                    Value::Int(PROFILE_SIDE),
                    Value::Int(s.side.constant()),
                    Value::Float(s.angle),
                ],
            ),
            (Feature::Revolve(_), None) => return Err(missing_axis(sketch)),
        };
        let features = get_object(reader, model, collection, &format!("Model.{collection}"))?;
        reader.release(model);
        let added = reader.act(Act::Call, features.into(), "AddFinite", &args, method)?;
        if let Value::Object(h) = added {
            reader.release(h);
        }
        reader.release(features);
        method
    };
    // The feature keeps its own profile; hidden, its dimensions no longer cover the part.
    if let Err(e) = reader.act(
        Act::Put,
        entry.profile.into(),
        "Visible",
        &[Value::Bool(false)],
        "Profile.Visible (put)",
    ) {
        refusal(e)?;
    }
    view::frame(reader, doc)?;
    let (after, last) = last_feature(reader, doc)?;
    let (volume, shells) = body_facts(reader, models)?;
    reader.release(models);
    Ok(FeatureDone { method, before, after, feature: last, volume, shells })
}

fn missing_axis(sketch: SketchId) -> BackendError {
    BackendError::NotFound { what: format!("an axis of revolution in {sketch}") }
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

/// The first model's body volume and number of shells (one for a connected body), `None`
/// when not answered.
fn body_facts<A: Automation>(
    reader: &mut Reader<'_, A>,
    models: Handle,
) -> Result<(Option<f64>, Option<usize>), BackendError> {
    let Some(model) = item(reader, models, 0, "Models.Item")? else {
        return Ok((None, None));
    };
    let body = reader.object(model.into(), "Body", "Model.Body")?;
    reader.release(model);
    let Object::Some(body) = body else {
        return Ok((None, None));
    };
    let volume = reader.float(body.into(), "Volume", "Body.Volume")?;
    let shells = match reader.object(body.into(), "Shells", "Body.Shells")? {
        Object::Some(shells) => {
            let n = count(reader, shells, "Shells.Count")?;
            reader.release(shells);
            n
        }
        Object::Nothing | Object::Unknown => None,
    };
    reader.release(body);
    Ok((volume, shells))
}
