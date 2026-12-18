// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_sweep`: a swept protrusion of a registered section sketch along an open path, which is
//! drawn here as a new profile, with the body's volume read before and after.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 in a scratch part. Lengths are metres.
//!
//! - The path: `ProfileSets.Add()` -> `ProfileSet.Profiles.Add(plane)` as for a sketch, then
//!   `Lines2d.AddBy2Points` and `Arcs2d.AddByCenterStartEnd`, and `Profile.End(0)`, which
//!   answers 0 for an open path.
//! - `Relations2d.AddKeypoint(a, key, b, key)` for every joint of the path. Without them the
//!   sweep follows the first element only and no error is raised, so a refused one ends the
//!   call. `Relations2d.AddTangent(a, b)` where two neighbours are tangent and one is an arc;
//!   a refused one is reported and does not end the call.
//! - First feature of a part: `Models.AddSweptProtrusion(...)` with the 15 arguments of
//!   [`sweep_args`]; it answers the model. With a body: `Models.Item(1)` ->
//!   `Model.SweptProtrusions` (property) -> `Add(...)` with the same arguments; it answers
//!   the feature, which is united with the body.
//! - The feature: `Status` (1216476311 is failed) and `Delete()`. `ProfileSet.Delete()`
//!   removes the path's profile.
//!
//! # A sweep that makes no body
//!
//! A section that is not square to the path, or a bend too tight for it, raises no error: the
//! feature is added with a failed status and no body, and a new part still has no model. Such
//! a feature is deleted again with the path's profile set, and the call ends with an error
//! that names the likely causes and what could not be deleted.

use se_com::automation::{Handle, Value};

use super::added::{after_add, sent};
use super::feature::{Part, finish, open_part};
use super::hole::hide;
use super::registry::Registry;
use super::sketch::{Collections, Opened, open_profile};
use super::volume::{VolumeRead, body_facts};
use super::{call_object, get_object, integer, refusal};
use crate::backend::BackendError;
use crate::backend::com::properties::{count, item};
use crate::backend::com::{Act, Automation, Object, Reader};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::sweep::{
    PROFILE_OPEN, PathJoint, SWEEP_EXTENT_NONE, SWEEP_MATERIAL_SIDE, SWEEP_PROFILE_KIND,
    SWEEP_ZERO, SweepDone, SweepSpec,
};
use crate::backend::modeling::{Element, Needs};

/// How many paths and how many sections one sweep gets.
const ONE: i64 = 1;

/// The path's profile as drawn.
struct Path {
    /// Its profile set, deleted again when the sweep fails.
    set: Handle,
    /// The profile.
    profile: Handle,
    /// The reference plane's name.
    plane_name: Option<String>,
    /// The tangent relations that were refused.
    tangents_refused: Vec<String>,
}

/// What the add call left.
struct Added {
    /// The member that was called, for the report.
    method: &'static str,
    /// The new feature, when the call answered it.
    feature: Option<Handle>,
    /// Whether the part had a body before.
    had_body: bool,
}

/// Sweep the section of `spec` along its path, drawn as a new profile. A sweep that makes no
/// body is deleted again and ends the call with an error.
pub(in crate::backend::com) fn sweep<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &SweepSpec,
) -> Result<SweepDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let entry = registry.sketch(spec.section, spec.document)?;
    let (part, existing) = open_part(reader, doc)?;
    let had_body = existing > 0;
    let mut before = VolumeRead::default();
    if had_body {
        before = body_facts(reader, part.models)?.volume;
    }
    let path = draw_path(reader, doc, spec)?;
    let added = match add(reader, &part, had_body, (path.profile, entry.profile)) {
        Ok(added) => added,
        Err(e) => return Err(discard(reader, path.set, e)),
    };
    // From here the feature is in the model: every error says so.
    if let Some(kept) = settle(reader, &part, &added, path.set).map_err(after_add)? {
        return Err(made_no_body(spec, &kept));
    }
    hide(reader, path.profile).map_err(after_add)?;
    reader.release(path.profile);
    reader.release(path.set);
    let feature = finish(reader, part, entry.profile, added.method)?;
    let Path { plane_name, tangents_refused, .. } = path;
    Ok(SweepDone {
        plane_name,
        volume_before: before.volume,
        before_accuracy: before.accuracy,
        had_body,
        tangents_refused,
        feature,
    })
}

/// A new profile on the path's plane with its elements drawn, its joints tied, and ended as
/// an open profile. A refusal on the way deletes the unfinished profile set again.
fn draw_path<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    spec: &SweepSpec,
) -> Result<Path, BackendError> {
    let Opened { planes, plane_name, set, profile, .. } = open_profile(reader, doc, spec.plane)?;
    reader.release(planes);
    match on_path(reader, profile, spec) {
        Ok(tangents_refused) => Ok(Path { set, profile, plane_name, tangents_refused }),
        Err(e) => Err(discard(reader, set, e)),
    }
}

/// Draw the elements in `profile`, tie them and end the profile. The tangent relations that
/// were refused.
fn on_path<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    spec: &SweepSpec,
) -> Result<Vec<String>, BackendError> {
    let mut collections = Collections::default();
    let mut drawn = Vec::with_capacity(spec.elements.len());
    for element in &spec.elements {
        drawn.push(collections.draw(reader, profile, element)?);
    }
    collections.release(reader);
    let refused = tie(reader, profile, (&drawn, spec))?;
    for handle in drawn {
        reader.release(handle);
    }
    let flags = [Value::Int(PROFILE_OPEN)];
    let ended = reader.act(Act::Call, profile.into(), "End", &flags, "Profile.End")?;
    let status = integer(&ended, "Profile.End")?;
    if status != 0 {
        return Err(BackendError::Failed {
            cause: format!(
                "Profile.End answered {status} for the path, so Solid Edge does not take it as \
                 a valid open profile"
            ),
        });
    }
    Ok(refused)
}

/// Tie every joint of the path with a key-point relation, and add a tangent relation where
/// the neighbours are tangent. The tangent relations that were refused, in words.
fn tie<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    (drawn, spec): (&[Handle], &SweepSpec),
) -> Result<Vec<String>, BackendError> {
    let mut refused = Vec::new();
    if spec.joints.is_empty() {
        return Ok(refused);
    }
    let relations = get_object(reader, profile, "Relations2d", "Profile.Relations2d")?;
    for joint in &spec.joints {
        let ends = joint.joint;
        let (a, b) = (drawn_at(drawn, ends.first)?, drawn_at(drawn, ends.second)?);
        let (key_a, key_b) = (Value::Int(ends.first_key), Value::Int(ends.second_key));
        let args = [Value::Object(a), key_a, Value::Object(b), key_b];
        let what = "Relations2d.AddKeypoint";
        let tied = reader
            .act(Act::Call, relations.into(), "AddKeypoint", &args, what)
            .map_err(|e| untied(e, joint))?;
        release_object(reader, &tied);
        let Some((first, second)) = tangent_order(spec, joint) else {
            continue;
        };
        let (first, second) = (drawn_at(drawn, first)?, drawn_at(drawn, second)?);
        let args = [Value::Object(first), Value::Object(second)];
        let what = "Relations2d.AddTangent";
        match reader.act(Act::Call, relations.into(), "AddTangent", &args, what) {
            Ok(added) => release_object(reader, &added),
            Err(e) => refused.push(format!("{}: {}", joint_words(joint), refusal(e)?)),
        }
    }
    reader.release(relations);
    Ok(refused)
}

/// The drawn element at `position`.
fn drawn_at(drawn: &[Handle], position: usize) -> Result<Handle, BackendError> {
    drawn.get(position).copied().ok_or_else(|| BackendError::Failed {
        cause: format!(
            "path element {} was not drawn, so its joint cannot be tied",
            position.saturating_add(1)
        ),
    })
}

/// Release the object a call answered, if it answered one.
fn release_object<A: Automation>(reader: &mut Reader<'_, A>, value: &Value) {
    if let Some(handle) = value.as_handle() {
        reader.release(handle);
    }
}

/// A joint in words, with the caller's element numbers.
fn joint_words(joint: &PathJoint) -> String {
    format!(
        "path elements {} and {}",
        joint.joint.first.saturating_add(1),
        joint.joint.second.saturating_add(1)
    )
}

/// A refused key-point relation, with why it ends the call.
fn untied(error: BackendError, joint: &PathJoint) -> BackendError {
    match error {
        BackendError::Failed { cause } => BackendError::Failed {
            cause: format!(
                "{cause}; the ends of {} could not be tied, and Solid Edge sweeps an untied \
                 path along its first element only",
                joint_words(joint)
            ),
        },
        other => other,
    }
}

/// The two elements of a tangent joint that get a tangent relation, a line first as for a
/// sketch. `None` for a corner and for two lines in one direction, which need none.
fn tangent_order(spec: &SweepSpec, joint: &PathJoint) -> Option<(usize, usize)> {
    if !joint.tangent {
        return None;
    }
    let (first, second) = (joint.joint.first, joint.joint.second);
    let is_line = |at: usize| matches!(spec.elements.get(at), Some(Element::Line { .. }));
    match (is_line(first), is_line(second)) {
        (true, true) => None,
        (false, true) => Some((second, first)),
        _ => Some((first, second)),
    }
}

/// The 15 arguments of a swept protrusion: one path and one section, both profiles, the
/// section's origin and segment map zero, material to the left, and no start or end extent.
fn sweep_args(path: Handle, section: Handle) -> Vec<Value> {
    let kinds = || Value::Array(vec![Value::Int(SWEEP_PROFILE_KIND)]);
    let zeros = || Value::Array(vec![Value::Int(SWEEP_ZERO)]);
    let no_extent = || [Value::Int(SWEEP_EXTENT_NONE), Value::Float(0.0), Value::Nothing];
    let mut args = vec![
        Value::Int(ONE),
        Value::ObjectArray(vec![path]),
        kinds(),
        Value::Int(ONE),
        Value::ObjectArray(vec![section]),
        kinds(),
        zeros(),
        zeros(),
        Value::Int(SWEEP_MATERIAL_SIDE),
    ];
    args.extend(no_extent());
    args.extend(no_extent());
    args
}

/// Add the swept protrusion: as the part's first feature, or to the first model's body. Only
/// the add itself changes the model; the lookups before it fail with nothing changed.
fn add<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: &Part,
    had_body: bool,
    (path, section): (Handle, Handle),
) -> Result<Added, BackendError> {
    let args = sweep_args(path, section);
    if !had_body {
        let method = "Models.AddSweptProtrusion";
        let call = reader.act(Act::Call, part.models.into(), "AddSweptProtrusion", &args, method);
        release_object(reader, &sent(call)?);
        return Ok(Added { method, feature: None, had_body });
    }
    let method = "SweptProtrusions.Add";
    let model = call_object(reader, part.models, "Item", &[Value::Int(1)], "Models.Item")?;
    let sweeps = get_object(reader, model, "SweptProtrusions", "Model.SweptProtrusions")?;
    reader.release(model);
    let feature = sent(reader.act(Act::Call, sweeps.into(), "Add", &args, method))?.as_handle();
    reader.release(sweeps);
    Ok(Added { method, feature, had_body })
}

/// The entry the add call put at the end of the feature list, when the list grew.
fn newest_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: &Part,
) -> Result<Option<Handle>, BackendError> {
    let what = "Document.DesignEdgebarFeatures";
    let Object::Some(features) = reader.object(part.doc.into(), "DesignEdgebarFeatures", what)?
    else {
        return Ok(None);
    };
    let total = count(reader, features, "EdgebarFeatures.Count")?;
    let grew = matches!((part.before, total), (Some(before), Some(now)) if now > before);
    let newest = match total.and_then(|n| n.checked_sub(1)) {
        Some(position) if grew => item(reader, features, position, "EdgebarFeatures.Item")?,
        _ => None,
    };
    reader.release(features);
    Ok(newest)
}

/// Look at the new feature. `None` when it is in order. A failed one (a failed status, or a
/// new part that still has no model) is deleted again with the path's profile `set`: then
/// what could not be deleted, empty when all went.
fn settle<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: &Part,
    added: &Added,
    set: Handle,
) -> Result<Option<Vec<String>>, BackendError> {
    let feature = match added.feature {
        Some(feature) => Some(feature),
        None => newest_feature(reader, part)?,
    };
    let status = match feature {
        Some(f) => reader.integer(f.into(), "Status", "SweptProtrusion.Status")?,
        None => None,
    };
    let no_model = !added.had_body && model_count(reader, part.models)? == 0;
    if status.map(FeatureStatus::from_raw) != Some(FeatureStatus::Failed) && !no_model {
        if let Some(f) = feature {
            reader.release(f);
        }
        return Ok(None);
    }
    let mut kept = Vec::new();
    if let Some(f) = feature {
        if let Err(e) = reader.act(Act::Call, f.into(), "Delete", &[], "SweptProtrusion.Delete") {
            kept.push(format!("the failed sweep stays in the feature list ({})", refusal(e)?));
        }
        reader.release(f);
    }
    if let Err(e) = reader.act(Act::Call, set.into(), "Delete", &[], "ProfileSet.Delete") {
        kept.push(format!("the path's profile stays in the document ({})", refusal(e)?));
    }
    Ok(Some(kept))
}

/// How many models the part has.
fn model_count<A: Automation>(
    reader: &mut Reader<'_, A>,
    models: Handle,
) -> Result<i64, BackendError> {
    let answer = reader.act(Act::Get, models.into(), "Count", &[], "Models.Count")?;
    integer(&answer, "Models.Count")
}

/// After a refusal before the sweep existed: delete the path's profile set and say what
/// became of it. Errors about the connection pass unchanged and nothing more is sent.
fn discard<A: Automation>(
    reader: &mut Reader<'_, A>,
    set: Handle,
    error: BackendError,
) -> BackendError {
    let BackendError::Failed { cause } = error else {
        return error;
    };
    let fate = match reader.act(Act::Call, set.into(), "Delete", &[], "ProfileSet.Delete") {
        Ok(_) => "was deleted again",
        Err(BackendError::Failed { .. }) => "stays in the document",
        Err(other) => return other,
    };
    let cause = format!("{cause} (nothing was swept; the path's profile {fate})");
    BackendError::Failed { cause }
}

/// The error for a sweep Solid Edge added with a failed status, with what could not be
/// deleted.
fn made_no_body(spec: &SweepSpec, kept: &[String]) -> BackendError {
    let cleaned = if kept.is_empty() {
        "so the feature and the path's profile were deleted again".to_owned()
    } else {
        format!("and deleting it did not fully work: {}", kept.join("; "))
    };
    BackendError::Failed {
        cause: format!(
            "the sweep of {} along the path made no body: Solid Edge added it with a failed \
             status and no error, {cleaned}. Likely causes: the section is not square to the \
             path where the path starts or ends, or the path has a bend tighter than the \
             section allows. Sketch {} is still there and can be swept again",
            spec.section, spec.section
        ),
    }
}
