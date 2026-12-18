// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_hole`: hole features at centres on a base reference plane of a registered part, with
//! the body's volume read before the call and after every hole.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 in a scratch part. Lengths are metres, hole angles degrees.
//!
//! - `PartDocument.HoleDataCollection` (property) and its `Add`: see `data`; a tapped hole's
//!   thread: see `thread`.
//! - `PartDocument.ProfileSets.Add()` -> `ProfileSet.Profiles.Add(plane)` as for a sketch,
//!   then `Profile.Holes2d` (property) -> `Holes2d.Add(x, y)` (method, the centre) and
//!   `Profile.End(1)`, which answers 0 for a valid profile. One centre per profile: with
//!   several centres in one profile only one hole is made.
//! - The two driving dimensions of a centre: see `locate`.
//! - `Models.Item(1)` -> `Model.Holes` (property) -> `Holes.AddFinite(profile, side, depth,
//!   hole data)` or `Holes.AddThroughAll(profile, side, hole data)` (methods). The side is 1
//!   (left) or 2 (right), as for a protrusion. One hole data per hole: two holes sharing one
//!   share its depth.
//! - Hole: `Status` (1216476310 OK, 1216476311 failed), `Name` (e.g. `Hole_3`), `Depth` (read
//!   for a finite hole only; it fails for a through-all hole) and `Delete()`.
//!   `ProfileSet.Delete()` removes the profile a deleted hole leaves behind.
//!
//! # A hole that removes nothing
//!
//! A hole off the part, on the wrong side, or with a counterbore that does not fit raises no
//! error: the feature is added with a failed status and removes nothing. Such a hole is
//! deleted again with its profile set, and the call ends with an error that names the likely
//! causes and the holes of this call that were added before it and stay. That hole data is
//! not deleted (the collection's count behaved oddly after a delete); only a tapped hole's data
//! whose thread is refused is, before any profile or feature uses it (measured to remove it).

use se_com::automation::{Handle, Target, Value};

use self::data::hole_data;
use self::locate::locate;
use super::feature::{Part, open_part};
use super::registry::Registry;
use super::volume::{VolumeRead, body_facts};
use super::{call_object, get_object, integer, refusal};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader, view};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::hole::{HoleDone, HoleExtent, HoleMade, HoleSpec, Located, in_units};
use crate::backend::modeling::{DocId, Needs, PROFILE_CLOSED, Point, VolumeAccuracy};

/// The objects every hole of one call needs, and what was asked.
struct Site<'a> {
    /// What to place.
    spec: &'a HoleSpec,
    /// `PartDocument.Models`.
    models: Handle,
    /// The first model's `Holes`.
    holes: Handle,
    /// `PartDocument.HoleDataCollection`.
    datas: Handle,
    /// `PartDocument.ProfileSets`.
    sets: Handle,
    /// `PartDocument.RefPlanes`.
    planes: Handle,
    /// The reference plane the centres lie on.
    plane: Handle,
    /// How many reference planes the document has.
    available: i64,
    /// The plane's name.
    plane_name: Option<String>,
}

impl Site<'_> {
    /// Release every handle.
    fn release<A: Automation>(&self, reader: &mut Reader<'_, A>) {
        for h in [self.models, self.holes, self.datas, self.sets, self.planes, self.plane] {
            reader.release(h);
        }
    }
}

/// What became of one centre.
enum Placed {
    /// A hole, and the body's shell count and how its volume was read after it.
    Made(Box<HoleMade>, Option<usize>, VolumeAccuracy),
    /// A failed feature, deleted again; with what could not be deleted, if anything.
    Failed(Option<String>),
}

/// Place the holes of `spec`, one feature per centre. The first hole that removes nothing
/// ends the call with an error; the holes before it stay.
pub(in crate::backend::com) fn hole<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &HoleSpec,
) -> Result<HoleDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let (part, existing) = open_part(reader, doc)?;
    let before = volume_before(reader, (&part, existing), spec.document)?;
    let site = open_site(reader, &part, spec)?;
    let plane_name = site.plane_name.clone();
    let mut done = HoleDone {
        plane_name,
        volume_before: before.volume,
        volume_accuracy: before.accuracy,
        holes: Vec::new(),
        shells: None,
    };
    for (index, centre) in spec.centres.iter().enumerate() {
        let placed = place(reader, &site, *centre).map_err(|e| noting_added(e, &done.holes))?;
        match placed {
            Placed::Made(made, shells, accuracy) => {
                done.shells = shells;
                done.volume_accuracy = done.volume_accuracy.with(accuracy);
                done.holes.push(*made);
            }
            Placed::Failed(kept) => {
                site.release(reader);
                view::frame(reader, doc)?;
                return Err(removed_nothing(spec, (index, kept), &done.holes));
            }
        }
    }
    site.release(reader);
    view::frame(reader, doc)?;
    Ok(done)
}

/// The body's volume before the first hole. A part with no body to put a hole in yet (no
/// model, or a volume of zero) is refused before anything changes.
fn volume_before<A: Automation>(
    reader: &mut Reader<'_, A>,
    (part, existing): (&Part, i64),
    document: DocId,
) -> Result<VolumeRead, BackendError> {
    let before = match existing {
        0 => VolumeRead::default(),
        _ => body_facts(reader, part.models)?.volume,
    };
    if existing == 0 || before.volume.is_some_and(|v| v <= 0.0) {
        reader.release(part.models);
        return Err(no_body(document));
    }
    Ok(before)
}

/// Get the plane, the first model's holes, the hole data collection and the profile sets.
/// Only gets and `Item` calls: nothing changes yet.
fn open_site<'a, A: Automation>(
    reader: &mut Reader<'_, A>,
    part: &Part,
    spec: &'a HoleSpec,
) -> Result<Site<'a>, BackendError> {
    let doc = part.doc;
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
    let plane_name = reader.string(plane.into(), "Name", "RefPlane.Name")?;
    let model = call_object(reader, part.models, "Item", &[Value::Int(1)], "Models.Item")?;
    let holes = get_object(reader, model, "Holes", "Model.Holes")?;
    reader.release(model);
    let what = "PartDocument.HoleDataCollection";
    let datas = get_object(reader, doc, "HoleDataCollection", what)?;
    let sets = get_object(reader, doc, "ProfileSets", "PartDocument.ProfileSets")?;
    let models = part.models;
    Ok(Site { spec, models, holes, datas, sets, planes, plane, available, plane_name })
}

/// One centre: its own hole data, checked (a tapped hole's thread read back), then its own
/// profile set and feature. A refusal before the hole exists deletes the unfinished profile
/// set again.
fn place<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    centre: Point,
) -> Result<Placed, BackendError> {
    let (data, thread) = hole_data(reader, site.datas, site.spec)?;
    let set = call_object(reader, site.sets, "Add", &[], "ProfileSets.Add")?;
    let mut placed = match on_profile(reader, site, (set, data, centre)) {
        Ok(placed) => placed,
        Err(e) => return Err(discard(reader, set, e)),
    };
    if let Placed::Made(made, ..) = &mut placed {
        made.thread = thread;
    }
    reader.release(set);
    reader.release(data);
    Ok(placed)
}

/// Draw the centre in a new profile of `set`, add the hole with `data` and read it back. A
/// hole with a failed status is deleted again with the profile set.
fn on_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (set, data, centre): (Handle, Handle, Point),
) -> Result<Placed, BackendError> {
    let (profile, x, y) = centre_profile(reader, site, (set, centre))?;
    let feature = add_feature(reader, site, (profile, data))?;
    let t = Target::from(feature);
    let status = reader.integer(t, "Status", "Hole.Status")?.map(FeatureStatus::from_raw);
    if status == Some(FeatureStatus::Failed) {
        let kept = remove(reader, feature, set)?;
        reader.release(feature);
        reader.release(profile);
        return Ok(Placed::Failed(kept));
    }
    let name = reader.string(t, "Name", "Hole.Name")?;
    let depth = match site.spec.shape.extent {
        HoleExtent::Finite { .. } => reader.float(t, "Depth", "Hole.Depth")?,
        // Measured: `Depth` fails for a through-all hole.
        HoleExtent::ThroughAll => None,
    };
    reader.release(feature);
    hide(reader, profile)?;
    reader.release(profile);
    let after = body_facts(reader, site.models)?;
    let volume_after = after.volume.volume;
    let made = HoleMade { centre, name, status, x, y, depth, volume_after, thread: None };
    Ok(Placed::Made(Box::new(made), after.shells, after.volume.accuracy))
}

/// A profile on the site's plane with one centre, located from the base axes and ended.
fn centre_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (set, centre): (Handle, Point),
) -> Result<(Handle, Located, Located), BackendError> {
    let profiles = get_object(reader, set, "Profiles", "ProfileSet.Profiles")?;
    let plane = [Value::Object(site.plane)];
    let profile = call_object(reader, profiles, "Add", &plane, "Profiles.Add")?;
    reader.release(profiles);
    let points = get_object(reader, profile, "Holes2d", "Profile.Holes2d")?;
    let xy = [Value::Float(centre.x), Value::Float(centre.y)];
    let point = call_object(reader, points, "Add", &xy, "Holes2d.Add")?;
    reader.release(points);
    let (x, y) = locate(reader, site, (profile, point), centre)?;
    reader.release(point);
    let validation = [Value::Int(PROFILE_CLOSED)];
    let ended = reader.act(Act::Call, profile.into(), "End", &validation, "Profile.End")?;
    let status = integer(&ended, "Profile.End")?;
    if status != 0 {
        return Err(BackendError::Failed {
            cause: format!(
                "Profile.End answered {status} for the profile of the hole's centre, so Solid \
                 Edge does not take it as valid"
            ),
        });
    }
    Ok((profile, x, y))
}

/// `Holes.AddFinite` or `Holes.AddThroughAll` on the first model: the new hole.
fn add_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (profile, data): (Handle, Handle),
) -> Result<Handle, BackendError> {
    let spec = site.spec;
    let (profile, data) = (Value::Object(profile), Value::Object(data));
    let side = Value::Int(spec.side.constant());
    match spec.shape.extent {
        HoleExtent::Finite { depth, .. } => {
            let args = [profile, side, Value::Float(depth), data];
            call_object(reader, site.holes, "AddFinite", &args, "Holes.AddFinite")
        }
        HoleExtent::ThroughAll => {
            let args = [profile, side, data];
            call_object(reader, site.holes, "AddThroughAll", &args, "Holes.AddThroughAll")
        }
    }
}

/// Delete a failed hole, then the profile set it leaves behind. What could not be deleted,
/// in words; `None` when both went.
fn remove<A: Automation>(
    reader: &mut Reader<'_, A>,
    feature: Handle,
    set: Handle,
) -> Result<Option<String>, BackendError> {
    let mut kept = Vec::new();
    for (target, what, word) in [
        (feature, "Hole.Delete", "the failed hole stays in the feature list"),
        (set, "ProfileSet.Delete", "its profile stays in the document"),
    ] {
        if let Err(e) = reader.act(Act::Call, target.into(), "Delete", &[], what) {
            kept.push(format!("{word} ({})", refusal(e)?));
        }
    }
    Ok(if kept.is_empty() { None } else { Some(kept.join("; ")) })
}

/// After a refusal before the hole existed: delete the unfinished profile set and say what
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
    let cause = format!("{cause} (the unfinished profile of this centre {fate})");
    BackendError::Failed { cause }
}

/// Hide the profile a hole or sweep used: the feature keeps it, and hidden its dimensions no
/// longer cover the part. A refusal does not undo or fail the feature.
pub(super) fn hide<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
) -> Result<(), BackendError> {
    let off = [Value::Bool(false)];
    let put = reader.act(Act::Put, profile.into(), "Visible", &off, "Profile.Visible (put)");
    if let Err(e) = put {
        refusal(e)?;
    }
    Ok(())
}

/// The holes of this call that were added and stay, as a sentence without its full stop.
fn added_text(added: &[HoleMade]) -> String {
    if added.is_empty() {
        return "No hole of this call was added".to_owned();
    }
    let name = |h: &HoleMade| h.name.clone().unwrap_or_else(|| "(no name)".to_owned());
    let names: Vec<String> = added.iter().map(name).collect();
    format!(
        "The first {} centre(s) of this call got their holes, which stay: {}",
        added.len(),
        names.join(", ")
    )
}

/// Adds to a failed call the holes that were added before it and stay.
fn noting_added(error: BackendError, added: &[HoleMade]) -> BackendError {
    match error {
        BackendError::Failed { cause } => {
            BackendError::Failed { cause: format!("{cause}. {}", added_text(added)) }
        }
        other => other,
    }
}

/// The error for a hole Solid Edge added with a failed status, from the centre's position
/// (0-based) and what could not be deleted.
fn removed_nothing(
    spec: &HoleSpec,
    (index, kept): (usize, Option<String>),
    added: &[HoleMade],
) -> BackendError {
    let centre = spec.centres.get(index).copied().unwrap_or(Point { x: 0.0, y: 0.0 });
    let cleaned = kept.map_or_else(
        || "so the feature and its profile were deleted again".to_owned(),
        |kept| format!("and deleting it did not fully work: {kept}"),
    );
    BackendError::Failed {
        cause: format!(
            "the hole at centre {} of {} ({}, {}) removed no material: Solid Edge added it \
             with a failed status and no error, {cleaned}. Likely causes: the centre is off \
             the part, the hole points away from the material (it went to the {} side; try \
             the other `side`), or its sizes do not fit the material there (a counterbore or \
             countersink too wide or too deep). {}",
            index.saturating_add(1),
            spec.centres.len(),
            in_units(centre.x, spec.units),
            in_units(centre.y, spec.units),
            spec.side.label(),
            added_text(added)
        ),
    }
}

/// The error for a part without a body.
fn no_body(document: DocId) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "a body in {document} to put a hole in (it has no solid yet; make one with \
             se_extrude or se_revolve first)"
        ),
    }
}

mod data;
mod locate;
mod thread;
