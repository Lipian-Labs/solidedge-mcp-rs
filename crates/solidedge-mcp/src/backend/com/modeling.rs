// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of the modeling tools and their session registry.
//!
//! # The registry
//!
//! The documents `se_part_new` created and the sketches `se_sketch` ended, by id, with the
//! handles the later calls need (document; profile and axis of revolution). These are the only
//! handles kept past a call; every other object a call obtains goes through the [`Reader`] and
//! is released before the call returns, also on error. When a call finds the connection lost
//! the registry is cleared (the session has dropped every handle by then).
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
//! - Re-read: the feature list members `se_features` reads, and `Model.Body` -> `Body.Volume`
//!   (cubic metres) and `Body.Shells` -> `Shells.Count` (read-only properties).

use se_com::automation::{AutomationError, Handle, Target, Value};

use super::features::feature_info;
use super::properties::{count, item};
use super::{Act, Automation, BackendError, ItemAccess, Object, Reader};
use crate::backend::DocumentKind;
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{
    DocId, Element, ExtrudeSpec, FeatureDone, MAX_DOCUMENTS, MAX_SKETCHES, NewPart, PART_PROG_ID,
    Registered, RevolveSpec, SketchDone, SketchId, SketchSpec,
};

/// `ModelingModeConstants`: synchronous and ordered.
const MODE_SYNCHRONOUS: i64 = 1;
/// See [`MODE_SYNCHRONOUS`].
const MODE_ORDERED: i64 = 2;
/// The profile side `AddFinite` gets (`igLeft`, as in the SDK's samples).
const PROFILE_SIDE: i64 = 1;

/// One registered sketch.
#[derive(Debug, Clone, Copy)]
struct SketchEntry {
    id: SketchId,
    doc: DocId,
    profile: Handle,
    axis: Option<Handle>,
}

/// The documents and sketches the modeling tools created, with their handles.
#[derive(Debug, Default)]
pub(super) struct Registry {
    last_doc: u32,
    last_sketch: u32,
    docs: Vec<(DocId, Handle)>,
    sketches: Vec<SketchEntry>,
}

impl Registry {
    /// What it holds, as plain ids.
    pub(super) fn view(&self) -> Registered {
        Registered {
            documents: self.docs.iter().map(|(id, _)| *id).collect(),
            sketches: self.sketches.iter().map(|s| (s.id, s.doc, s.axis.is_some())).collect(),
        }
    }

    fn handles(&self) -> Vec<Handle> {
        let mut all: Vec<Handle> = self.docs.iter().map(|(_, h)| *h).collect();
        for s in &self.sketches {
            all.push(s.profile);
            all.extend(s.axis);
        }
        all
    }

    fn doc(&self, id: DocId) -> Result<Handle, BackendError> {
        self.docs.iter().find(|(d, _)| *d == id).map(|(_, h)| *h).ok_or_else(|| {
            BackendError::NotFound {
                what: format!(
                    "document {id} (only documents se_part_new created in this session can be \
                     named; it may have been forgotten when the connection was lost)"
                ),
            }
        })
    }

    fn sketch(&self, id: SketchId, doc: DocId) -> Result<SketchEntry, BackendError> {
        let entry = self.sketches.iter().find(|s| s.id == id).copied().ok_or_else(|| {
            BackendError::NotFound {
                what: format!("sketch {id} (only sketches se_sketch ended in this session)"),
            }
        })?;
        if entry.doc != doc {
            return Err(BackendError::NotFound {
                what: format!("sketch {id} in {doc} (it belongs to {})", entry.doc),
            });
        }
        Ok(entry)
    }

    fn add_doc(&mut self, handle: Handle) -> DocId {
        self.last_doc = self.last_doc.saturating_add(1);
        let id = DocId(self.last_doc);
        self.docs.push((id, handle));
        id
    }

    fn add_sketch(&mut self, doc: DocId, profile: Handle, axis: Option<Handle>) -> SketchId {
        self.last_sketch = self.last_sketch.saturating_add(1);
        let id = SketchId(self.last_sketch);
        self.sketches.push(SketchEntry { id, doc, profile, axis });
        id
    }
}

/// Forget every registered object, releasing its handle (a handle the worker still refuses
/// goes to `leftover`; a stale one counts as released). Ids are never reused.
pub(super) fn forget_all<A: Automation>(
    auto: &A,
    registry: &mut Registry,
    leftover: &mut Vec<Handle>,
) {
    for handle in registry.handles() {
        match auto.release(handle) {
            Ok(()) | Err(AutomationError::StaleHandle { .. }) => {}
            Err(_) => leftover.push(handle),
        }
    }
    registry.docs.clear();
    registry.sketches.clear();
}

/// Run one modeling call with a [`Reader`] (released when it returns) and the registry, which
/// is cleared when the call finds the connection lost.
pub(super) fn run<A: Automation, T>(
    auto: &A,
    leftover: &mut Vec<Handle>,
    item: &mut Option<ItemAccess>,
    registry: &mut Registry,
    act: impl FnOnce(&mut Reader<'_, A>, &mut Registry) -> Result<T, BackendError>,
) -> Result<T, BackendError> {
    let result = {
        let mut reader = Reader::new(auto, leftover, item);
        act(&mut reader, registry)
    };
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

/// Adds a failed call's note that the new document is registered.
fn noting(id: DocId) -> impl Fn(BackendError) -> BackendError {
    move |e| match e {
        BackendError::Failed { cause } => BackendError::Failed {
            cause: format!("{cause} (the new document exists and is registered as {id})"),
        },
        other => other,
    }
}

pub(super) fn part_new<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
) -> Result<NewPart, BackendError> {
    if registry.docs.len() >= MAX_DOCUMENTS {
        return Err(BackendError::Failed {
            cause: format!(
                "this session already holds {MAX_DOCUMENTS} documents it created; no more are \
                 created"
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

/// The collections of a profile, taken when first needed.
#[derive(Default)]
struct Collections {
    lines: Option<Handle>,
    arcs: Option<Handle>,
    circles: Option<Handle>,
}

impl Collections {
    fn get<A: Automation>(
        slot: &mut Option<Handle>,
        reader: &mut Reader<'_, A>,
        profile: Handle,
        member: &str,
    ) -> Result<Handle, BackendError> {
        if let Some(h) = *slot {
            return Ok(h);
        }
        let h = get_object(reader, profile, member, &format!("Profile.{member}"))?;
        *slot = Some(h);
        Ok(h)
    }
}

pub(super) fn sketch<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &SketchSpec,
) -> Result<SketchDone, BackendError> {
    let doc = registry.doc(spec.document)?;
    if registry.sketches.len() >= MAX_SKETCHES {
        return Err(BackendError::Failed {
            cause: format!("this session already holds {MAX_SKETCHES} sketches"),
        });
    }
    let planes = get_object(reader, doc, "RefPlanes", "PartDocument.RefPlanes")?;
    let available = integer(
        &reader.act(Act::Get, planes.into(), "Count", &[], "RefPlanes.Count")?,
        "RefPlanes.Count",
    )?;
    let index = i64::from(spec.plane);
    if index > available {
        return Err(BackendError::NotFound {
            what: format!("reference plane {index} (the document has {available})"),
        });
    }
    let plane = call_object(reader, planes, "Item", &[Value::Int(index)], "RefPlanes.Item")?;
    reader.release(planes);
    let plane_name = reader.string(plane.into(), "Name", "RefPlane.Name")?;
    let sets = get_object(reader, doc, "ProfileSets", "PartDocument.ProfileSets")?;
    let set = call_object(reader, sets, "Add", &[], "ProfileSets.Add")?;
    reader.release(sets);
    let profiles = get_object(reader, set, "Profiles", "ProfileSet.Profiles")?;
    reader.release(set);
    let profile = call_object(reader, profiles, "Add", &[Value::Object(plane)], "Profiles.Add")?;
    reader.release(profiles);
    reader.release(plane);

    let mut c = Collections::default();
    let mut drawn = Vec::with_capacity(spec.elements.len());
    for element in &spec.elements {
        let handle = match *element {
            Element::Line { start, end } => {
                let lines = Collections::get(&mut c.lines, reader, profile, "Lines2d")?;
                call_object(
                    reader,
                    lines,
                    "AddBy2Points",
                    &[
                        Value::Float(start.x),
                        Value::Float(start.y),
                        Value::Float(end.x),
                        Value::Float(end.y),
                    ],
                    "Lines2d.AddBy2Points",
                )?
            }
            Element::Arc { centre, start, end } => {
                let arcs = Collections::get(&mut c.arcs, reader, profile, "Arcs2d")?;
                call_object(
                    reader,
                    arcs,
                    "AddByCenterStartEnd",
                    &[
                        Value::Float(centre.x),
                        Value::Float(centre.y),
                        Value::Float(start.x),
                        Value::Float(start.y),
                        Value::Float(end.x),
                        Value::Float(end.y),
                    ],
                    "Arcs2d.AddByCenterStartEnd",
                )?
            }
            Element::Circle { centre, radius } => {
                let circles = Collections::get(&mut c.circles, reader, profile, "Circles2d")?;
                call_object(
                    reader,
                    circles,
                    "AddByCenterRadius",
                    &[Value::Float(centre.x), Value::Float(centre.y), Value::Float(radius)],
                    "Circles2d.AddByCenterRadius",
                )?
            }
        };
        drawn.push(handle);
    }
    if !spec.joints.is_empty() {
        let relations = get_object(reader, profile, "Relations2d", "Profile.Relations2d")?;
        for joint in &spec.joints {
            let (Some(&a), Some(&b)) = (drawn.get(joint.first), drawn.get(joint.second)) else {
                continue;
            };
            let relation = reader.act(
                Act::Call,
                relations.into(),
                "AddKeypoint",
                &[
                    Value::Object(a),
                    Value::Int(joint.first_key),
                    Value::Object(b),
                    Value::Int(joint.second_key),
                ],
                "Relations2d.AddKeypoint",
            )?;
            if let Value::Object(h) = relation {
                reader.release(h);
            }
        }
        reader.release(relations);
    }
    let axis = match spec.axis {
        Some((a, b)) => {
            let lines = Collections::get(&mut c.lines, reader, profile, "Lines2d")?;
            let line = call_object(
                reader,
                lines,
                "AddBy2Points",
                &[Value::Float(a.x), Value::Float(a.y), Value::Float(b.x), Value::Float(b.y)],
                "Lines2d.AddBy2Points (axis)",
            )?;
            let refaxis = call_object(
                reader,
                profile,
                "SetAxisOfRevolution",
                &[Value::Object(line)],
                "Profile.SetAxisOfRevolution",
            )?;
            reader.release(line);
            Some(refaxis)
        }
        None => None,
    };
    for h in drawn.into_iter().chain([c.lines, c.arcs, c.circles].into_iter().flatten()) {
        reader.release(h);
    }
    let validation = spec.validation();
    let status = integer(
        &reader.act(Act::Call, profile.into(), "End", &[Value::Int(validation)], "Profile.End")?,
        "Profile.End",
    )?;
    let id = if status == 0 {
        reader.keep(profile);
        if let Some(h) = axis {
            reader.keep(h);
        }
        Some(registry.add_sketch(spec.document, profile, axis))
    } else {
        None
    };
    Ok(SketchDone {
        id,
        plane_name,
        elements: spec.elements.len(),
        joints: spec.joints.len(),
        axis: axis.is_some(),
        validation,
        status,
    })
}

/// The feature to add.
enum Feature<'a> {
    Extrude(&'a ExtrudeSpec),
    Revolve(&'a RevolveSpec),
}

pub(super) fn extrude<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &ExtrudeSpec,
) -> Result<FeatureDone, BackendError> {
    add_feature(reader, registry, spec.document, spec.sketch, &Feature::Extrude(spec))
}

pub(super) fn revolve<A: Automation>(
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

#[cfg(test)]
mod tests;
