// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_hole`: hole features at centres on a base reference plane of a registered part, with
//! the body's volume read before the call and after every hole.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 in a scratch part. Lengths are metres, hole angles degrees.
//!
//! - `PartDocument.HoleDataCollection` (property) and its `Add`: see `data`; a tapped hole's
//!   thread: see `thread`, and a pipe size's family, label and table data: see `pipe`; a
//!   tapered hole's taper: see `taper`; chamfers and the other options
//!   of the hole data: see `options`; tolerances and a fit class's read-back: see `tolerance`.
//! - `PartDocument.ProfileSets.Add()` -> `ProfileSet.Profiles.Add(plane)` as for a sketch,
//!   then `Profile.Holes2d` (property) -> `Holes2d.Add(x, y)` (method, the centre) and
//!   `Profile.End(1)`, which answers 0 for a valid profile. One centre per profile: with
//!   several centres in one profile only one hole is made.
//! - The two driving dimensions of a centre: see `locate`.
//! - `Models.Item(1)` -> `Model.Holes` (property) -> `Holes.AddFinite(profile, side, depth,
//!   hole data)`, `Holes.AddThroughAll(profile, side, hole data)` or
//!   `Holes.AddThroughNext(profile, side, hole data)` (methods). The side is 1 (left) or 2
//!   (right), as for a protrusion. One hole data per hole: two holes sharing one share its
//!   depth. A through-next hole ends at the next face of the body (in a plain block, the far
//!   face); its `ExtentType` reads 14 (13 finite, 16 through all), which the tool does not read.
//! - Between two reference planes: `Holes.AddFromTo(profile, from plane, to plane, hole data)`
//!   (method), with no side; the planes are fetched as for a from/to extrusion (see `between`
//!   and `from_to`). A simple or a cosmetic tapped hole runs exactly between the planes in
//!   either order (6 mm from 12 to 20 mm off plane 1: 226.19 mm^3), and its `ExtentType` reads
//!   15. A counterbore or countersink hole does not: Solid Edge ignores `from`, puts the head on
//!   the profile plane and ends the hole on `to`, so such a hole must start on its plane (see
//!   the plain data's `between`).
//! - For a tapped hole whose thread is to be modelled only: `Holes.AddFiniteEx(profile, side,
//!   depth, hole data, true)`, `Holes.AddThroughAllEx(profile, side, hole data, true)` or
//!   `Holes.AddThroughNextEx(profile, side, hole data, true)`, the same calls with one more
//!   boolean, the physical thread, at the end. With `true` the thread is modelled in the same
//!   call (with `false` they behave as the plain calls, which every other hole keeps using).
//!   Between two planes `Holes.AddFromToEx(profile, from plane, to plane, hole data, true)` is
//!   called as the other `Ex` forms, and checked after the add by `CreatePhysicalThread`.
//! - Hole: `Status` (1216476310 OK, 1216476311 failed), `Name` (e.g. `Hole_3`), `Depth` (read
//!   for a finite hole only; it fails for a through-all hole and is not asked of a through-next
//!   one) and `Delete()`.
//!   `ProfileSet.Delete()` removes the profile a deleted hole leaves behind.
//! - Hole: `CreatePhysicalThread` (boolean property), read only after an `Ex` call. It reads
//!   true once a physical thread was modelled, false otherwise.
//!
//! # A hole that removes nothing
//!
//! A hole off the part, on the wrong side, or with a counterbore that does not fit raises no
//! error: the feature is added with a failed status and removes nothing. Such a hole is
//! deleted again with its profile set, and the call ends with an error that names the likely
//! causes and the holes of this call that were added before it and stay. That hole data is
//! not deleted (the collection's count behaved oddly after a delete); only a tapped hole's data
//! whose thread is refused is, before any profile or feature uses it (measured to remove it).
//!
//! # A thread that is not modelled
//!
//! Solid Edge raises no error when it cannot model a thread either: without `Fit` put first,
//! or for a size whose row in the hole database has no pitch (Solid Edge reads the database
//! when it starts), an `Ex` call with `true` answers a normal hole with a cosmetic thread and
//! `CreatePhysicalThread` reads false. Such a hole is deleted again with its profile set, as
//! a hole that removes nothing, and the error names the likely cause.

use se_com::automation::{Handle, Target, Value};

use self::between::with_planes;
use self::data::hole_data;
use self::errors::{no_body, noting_added, undone};
use self::locate::locate;
use super::feature::{Part, open_part};
use super::from_to::Planes;
use super::registry::Registry;
use super::volume::{VolumeRead, body_facts};
use super::{call_object, get_object, integer, refusal};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader, view};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::hole::{
    HoleDone, HoleExtent, HoleMade, HoleSpec, Located, ThreadRead,
};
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
    /// The two planes of a from/to hole, set by `between::with_planes`; `None` for any other.
    between: Option<Planes>,
}

impl Site<'_> {
    /// Release every handle, and the base planes fetched for a from/to hole.
    fn release<A: Automation>(self, reader: &mut Reader<'_, A>) {
        for h in [self.models, self.holes, self.datas, self.sets, self.planes, self.plane] {
            reader.release(h);
        }
        if let Some(between) = self.between {
            between.release(reader);
        }
    }
}

/// Why a hole Solid Edge added was deleted again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Undone {
    /// Its status is failed: it removed nothing.
    RemovedNothing,
    /// Its thread was asked to be modelled, and `CreatePhysicalThread` did not read true.
    NotModelled,
}

/// What became of one centre.
enum Placed {
    /// A hole, and the body's shell count and how its volume was read after it.
    Made(Box<HoleMade>, Option<usize>, VolumeAccuracy),
    /// A feature deleted again, why, and what could not be deleted, if anything.
    Undone(Undone, Option<String>),
}

/// Place the holes of `spec`, one feature per centre. The first hole that removes nothing,
/// or whose thread was asked to be modelled and was not, ends the call with an error; the
/// holes before it stay.
pub(in crate::backend::com) fn hole<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &HoleSpec,
) -> Result<HoleDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let (part, existing) = open_part(reader, doc)?;
    let before = volume_before(reader, (&part, existing), spec.document)?;
    let site = open_site(reader, &part, spec)?;
    let site = with_planes(reader, registry, site)?;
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
            Placed::Undone(why, kept) => {
                site.release(reader);
                view::frame(reader, doc)?;
                return Err(undone(spec, (index, why, kept), &done.holes));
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
    let between = None;
    Ok(Site { spec, models, holes, datas, sets, planes, plane, available, plane_name, between })
}

/// One centre: its own hole data, checked (a tapped hole's thread and a fit class read
/// back), then its own profile set and feature. A refusal before the hole exists deletes the
/// unfinished profile set again.
fn place<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    centre: Point,
) -> Result<Placed, BackendError> {
    let (data, read) = hole_data(reader, site.datas, site.spec)?;
    let set = call_object(reader, site.sets, "Add", &[], "ProfileSets.Add")?;
    let mut placed = match on_profile(reader, site, (set, data, centre)) {
        Ok(placed) => placed,
        Err(e) => return Err(discard(reader, set, e)),
    };
    if let Placed::Made(made, ..) = &mut placed {
        // A hole whose thread was to be modelled and was not is never made (see `undone_why`).
        let physical = site.spec.shape.models_thread();
        made.thread = read.thread.map(|thread| ThreadRead { physical, ..thread });
        made.fit = read.fit;
    }
    reader.release(set);
    reader.release(data);
    Ok(placed)
}

/// Draw the centre in a new profile of `set`, add the hole with `data` and read it back. A
/// hole with a failed status, or whose thread was to be modelled and was not, is deleted again
/// with the profile set.
fn on_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (set, data, centre): (Handle, Handle, Point),
) -> Result<Placed, BackendError> {
    let (profile, x, y) = centre_profile(reader, site, (set, centre))?;
    let feature = add_feature(reader, site, (profile, data))?;
    let t = Target::from(feature);
    let status = reader.integer(t, "Status", "Hole.Status")?.map(FeatureStatus::from_raw);
    if let Some(why) = undone_why(reader, site, (feature, status))? {
        let kept = remove(reader, feature, set)?;
        reader.release(feature);
        reader.release(profile);
        return Ok(Placed::Undone(why, kept));
    }
    let name = reader.string(t, "Name", "Hole.Name")?;
    let depth = match site.spec.shape.extent {
        HoleExtent::Finite { .. } => reader.float(t, "Depth", "Hole.Depth")?,
        // Measured: `Depth` fails for a through-all hole. A through-next or from/to hole has
        // no depth of its own either.
        HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. } => None,
    };
    reader.release(feature);
    hide(reader, profile)?;
    reader.release(profile);
    let after = body_facts(reader, site.models)?;
    let volume_after = after.volume.volume;
    // What the hole data read back (a thread, a fit class's limits) is added by `place`.
    let (thread, fit) = (None, None);
    let made = HoleMade { centre, name, status, x, y, depth, volume_after, thread, fit };
    Ok(Placed::Made(Box::new(made), after.shells, after.volume.accuracy))
}

/// Why the new hole `feature` of `status` must be deleted again, if it must: a failed status,
/// or a thread asked to be modelled whose `CreatePhysicalThread` does not read true. Solid
/// Edge raises no error for either.
fn undone_why<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (feature, status): (Handle, Option<FeatureStatus>),
) -> Result<Option<Undone>, BackendError> {
    if status == Some(FeatureStatus::Failed) {
        return Ok(Some(Undone::RemovedNothing));
    }
    if !site.spec.shape.models_thread() {
        return Ok(None);
    }
    let what = "Hole.CreatePhysicalThread";
    let modelled = reader.boolean(feature.into(), "CreatePhysicalThread", what)?;
    Ok((modelled != Some(true)).then_some(Undone::NotModelled))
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

/// `Holes.AddFinite`, `Holes.AddThroughAll`, `Holes.AddThroughNext` on the first model, or
/// `Holes.AddFromTo` with the site's two planes and no side, or their `Ex` form with the
/// physical thread `true` last when the thread is to be modelled: the new hole.
fn add_feature<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (profile, data): (Handle, Handle),
) -> Result<Handle, BackendError> {
    let shape = &site.spec.shape;
    let (object, held) = (Value::Object(profile), Value::Object(data));
    let side = Value::Int(site.spec.side.constant());
    let mut args = match (shape.extent, &site.between) {
        (HoleExtent::Finite { depth, .. }, _) => vec![object, side, Value::Float(depth), held],
        (HoleExtent::ThroughAll | HoleExtent::ThroughNext, _) => vec![object, side, held],
        (HoleExtent::FromTo { .. }, Some(between)) => between.hole_arguments(profile, data),
        (HoleExtent::FromTo { .. }, None) => return Err(planes_missing()),
    };
    let physical = shape.models_thread();
    if physical {
        args.push(Value::Bool(true));
    }
    let (member, what) = add_method(shape.extent, physical);
    call_object(reader, site.holes, member, &args, what)
}

/// The `Holes` method that adds a hole of `extent`, and its name for errors: the `Ex` form,
/// which takes the physical thread last, only for a thread that is to be modelled.
fn add_method(extent: HoleExtent, physical: bool) -> (&'static str, &'static str) {
    match (extent, physical) {
        (HoleExtent::FromTo { .. }, false) => ("AddFromTo", "Holes.AddFromTo"),
        (HoleExtent::FromTo { .. }, true) => ("AddFromToEx", "Holes.AddFromToEx"),
        (HoleExtent::Finite { .. }, false) => ("AddFinite", "Holes.AddFinite"),
        (HoleExtent::Finite { .. }, true) => ("AddFiniteEx", "Holes.AddFiniteEx"),
        (HoleExtent::ThroughAll, false) => ("AddThroughAll", "Holes.AddThroughAll"),
        (HoleExtent::ThroughAll, true) => ("AddThroughAllEx", "Holes.AddThroughAllEx"),
        (HoleExtent::ThroughNext, false) => ("AddThroughNext", "Holes.AddThroughNext"),
        (HoleExtent::ThroughNext, true) => ("AddThroughNextEx", "Holes.AddThroughNextEx"),
    }
}

/// The error for a from/to hole whose site holds no planes: `between::with_planes` sets them
/// before any hole, so this stops the call before a wrong add instead.
fn planes_missing() -> BackendError {
    BackendError::Failed {
        cause: "the from/to hole's planes were not fetched, so no hole was added".to_owned(),
    }
}

/// Delete a failed hole (or one whose thread was not modelled), then the profile set it leaves
/// behind. What could not be deleted,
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

mod between;
mod data;
mod errors;
mod locate;
mod options;
mod pipe;
mod taper;
mod thread;
mod tolerance;
