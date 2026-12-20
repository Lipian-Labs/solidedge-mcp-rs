// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_sketch`: a profile on a base reference plane, or on a plane `se_plane` made, with the
//! checked geometry, its relations and dimensions, its axis of revolution, then `Profile.End`;
//! registered when that passes. A sketch that fails, or whose profile `Profile.End` refuses,
//! deletes its profile set again.
//!
//! The base axes are the other two base planes projected (`Profile.ProjectRefPlane`); on an
//! angled plane two fixed construction lines (`axes`). A registered sketch on a made plane
//! then reads back its frame (`frame`).

use se_com::automation::{Handle, Value};

use self::axes::construction_axes;
use self::frame::read_frame;
use super::closed::has_room;
use super::constrain::{Objects, constrain};
use super::registry::Registry;
use super::unfinished::{abandon, remove_set};
use super::{call_object, get_object, integer};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader, view};
use crate::backend::constraints::{self, ConstraintReport};
use crate::backend::modeling::{Element, MAX_SKETCHES, Needs, SketchDone, SketchId, SketchSpec};

/// The collections of a profile, taken when first needed.
#[derive(Default)]
pub(super) struct Collections {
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

    /// Draw `element` in `profile`: the new line, arc or circle.
    pub(super) fn draw<A: Automation>(
        &mut self,
        reader: &mut Reader<'_, A>,
        profile: Handle,
        element: &Element,
    ) -> Result<Handle, BackendError> {
        let (slot, collection, member, numbers) = match *element {
            Element::Line { start, end } => {
                (&mut self.lines, "Lines2d", "AddBy2Points", vec![start.x, start.y, end.x, end.y])
            }
            Element::Arc { centre, start, end } => (
                &mut self.arcs,
                "Arcs2d",
                "AddByCenterStartEnd",
                vec![centre.x, centre.y, start.x, start.y, end.x, end.y],
            ),
            Element::Circle { centre, radius } => (
                &mut self.circles,
                "Circles2d",
                "AddByCenterRadius",
                vec![centre.x, centre.y, radius],
            ),
        };
        let target = Collections::get(slot, reader, profile, collection)?;
        let args: Vec<Value> = numbers.into_iter().map(Value::Float).collect();
        call_object(reader, target, member, &args, &format!("{collection}.{member}"))
    }

    /// Release the collections taken.
    pub(super) fn release<A: Automation>(self, reader: &mut Reader<'_, A>) {
        for h in [self.lines, self.arcs, self.circles].into_iter().flatten() {
            reader.release(h);
        }
    }
}

/// A new profile on a base reference plane, with what was opened to make it.
pub(super) struct Opened {
    /// `PartDocument.RefPlanes`; the caller releases it.
    pub(super) planes: Handle,
    /// How many reference planes the document has.
    pub(super) available: i64,
    /// The plane's name.
    pub(super) plane_name: Option<String>,
    /// The new profile set.
    pub(super) set: Handle,
    /// Its profile, on the plane.
    pub(super) profile: Handle,
}

/// The plane a new profile goes on.
#[derive(Debug, Clone, Copy)]
pub(super) enum OnPlane {
    /// Base reference plane 1 to 3, fetched and released again.
    Base(u8),
    /// The kept handle of a plane `se_plane` made; it stays with the registry and is not
    /// released here.
    Made(Handle),
}

/// Add a profile set to `doc` with one profile on base reference plane `plane` (1-based). A
/// failure after the profile set was added deletes it again (see `unfinished`).
pub(super) fn open_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    plane: u8,
) -> Result<Opened, BackendError> {
    open_profile_on(reader, doc, OnPlane::Base(plane))
}

/// As [`open_profile`], on the plane `on`: a base plane, or a plane `se_plane` made.
pub(super) fn open_profile_on<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    on: OnPlane,
) -> Result<Opened, BackendError> {
    let planes = get_object(reader, doc, "RefPlanes", "PartDocument.RefPlanes")?;
    let available = integer(
        &reader.act(Act::Get, planes.into(), "Count", &[], "RefPlanes.Count")?,
        "RefPlanes.Count",
    )?;
    let (on, is_kept) = match on {
        OnPlane::Made(kept) => (kept, true),
        OnPlane::Base(plane) => {
            let index = i64::from(plane);
            if index > available {
                return Err(BackendError::NotFound {
                    what: format!("reference plane {index} (the document has {available})"),
                });
            }
            let item = [Value::Int(index)];
            (call_object(reader, planes, "Item", &item, "RefPlanes.Item")?, false)
        }
    };
    let plane_name = reader.string(on.into(), "Name", "RefPlane.Name")?;
    let sets = get_object(reader, doc, "ProfileSets", "PartDocument.ProfileSets")?;
    let set = call_object(reader, sets, "Add", &[], "ProfileSets.Add")?;
    reader.release(sets);
    let profile = match first_profile(reader, set, on) {
        Ok(profile) => profile,
        Err(e) => return Err(abandon(reader, set, e)),
    };
    if !is_kept {
        reader.release(on);
    }
    Ok(Opened { planes, available, plane_name, set, profile })
}

/// A new profile of `set` on reference plane `on`.
fn first_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    set: Handle,
    on: Handle,
) -> Result<Handle, BackendError> {
    let profiles = get_object(reader, set, "Profiles", "ProfileSet.Profiles")?;
    let profile = call_object(reader, profiles, "Add", &[Value::Object(on)], "Profiles.Add")?;
    reader.release(profiles);
    Ok(profile)
}

/// What a sketch's profile got before it was ended, and what `Profile.End` answered.
struct Built {
    /// The relations and dimensions added or refused.
    report: ConstraintReport,
    /// The axis of revolution `Profile.SetAxisOfRevolution` answered.
    axis: Option<Handle>,
    /// What `Profile.End` returned (0: valid).
    status: i64,
}

/// The elements drawn in a profile and the axis line, with the collections taken.
struct Drawn {
    collections: Collections,
    elements: Vec<Handle>,
    axis_line: Option<Handle>,
}

/// Create the sketch `spec` describes in its registered document. A full registry first drops
/// the documents closed in Solid Edge. A sketch that fails after its profile set was added, or
/// whose profile `Profile.End` refuses, deletes the profile set again (see `unfinished`).
pub(in crate::backend::com) fn sketch<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &SketchSpec,
) -> Result<SketchDone, BackendError> {
    registry.doc(spec.document, Needs::Part)?;
    if !has_room(reader, registry, |g| g.sketch_count() >= MAX_SKETCHES)? {
        return Err(BackendError::Failed {
            cause: format!("this session already holds {MAX_SKETCHES} sketches"),
        });
    }
    let doc = registry.doc(spec.document, Needs::Part)?;
    let opened = open_profile_on(reader, doc, on_plane(registry, spec)?)?;
    let built = build(reader, &opened, spec);
    let built = match built.and_then(|b| view::frame(reader, doc).map(|_| b)) {
        Ok(built) => built,
        Err(e) => return Err(abandon(reader, opened.set, e)),
    };
    let leftover = (built.status != 0).then(|| remove_set(reader, opened.set));
    reader.release(opened.set);
    let ended = (spec, opened.profile, built.axis);
    let id = (built.status == 0).then(|| register(reader, registry, ended));
    // Last, and only a check for the caller: the sketch is ended and registered by then.
    let frame = match (id, spec.on) {
        (Some(_), Some(_)) => read_frame(reader, opened.profile)?,
        _ => None,
    };
    Ok(SketchDone {
        id,
        plane_name: opened.plane_name,
        elements: spec.elements.len(),
        constraints: built.report,
        axis: built.axis.is_some(),
        validation: spec.validation(),
        status: built.status,
        leftover,
        frame,
    })
}

/// The plane `spec` is drawn on: the kept handle of a made plane (it must belong to the
/// document), or a base plane.
fn on_plane(registry: &Registry, spec: &SketchSpec) -> Result<OnPlane, BackendError> {
    match (spec.on, spec.plane) {
        (Some(id), _) => Ok(OnPlane::Made(registry.plane(id, spec.document)?.handle)),
        (None, Some(plane)) => Ok(OnPlane::Base(plane)),
        (None, None) => Err(BackendError::Failed {
            cause: "the sketch names neither a base plane nor a plane se_plane made".to_owned(),
        }),
    }
}

/// Register a valid sketch: its profile and axis are kept past the call. Its plane and loops
/// are noted for `se_sweep`'s section check only on a base plane or a plane parallel to one:
/// the check knows base planes only.
fn register<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    (spec, profile, axis): (&SketchSpec, Handle, Option<Handle>),
) -> SketchId {
    reader.keep(profile);
    if let Some(h) = axis {
        reader.keep(h);
    }
    let id = registry.add_sketch(spec.document, profile, axis);
    if let Some(plane) = spec.plane {
        registry.note_section(id, plane, spec.loops);
    }
    id
}

/// Draw, constrain and end the profile of `opened`, and read whether it is under-defined. The
/// base axes, projected or drawn, are released before the profile is ended.
fn build<A: Automation>(
    reader: &mut Reader<'_, A>,
    opened: &Opened,
    spec: &SketchSpec,
) -> Result<Built, BackendError> {
    let profile = opened.profile;
    let mut drawn = draw_all(reader, profile, spec)?;
    let mut plan = constraints::plan(spec);
    // After the elements and the axis line, so construction lines shift no element's place.
    let base = match (plan.needs_base(), spec.plane) {
        (false, _) => None,
        (true, Some(plane)) => {
            base_axes(reader, profile, opened.planes, opened.available, i64::from(plane))?
        }
        (true, None) => {
            construction_axes(reader, (profile, &mut drawn.collections), (&mut plan, spec))?
        }
    };
    reader.release(opened.planes);
    let objects = Objects { drawn: &drawn.elements, axis: drawn.axis_line, base };
    let mut report = constrain(reader, profile, &plan, &objects, spec)?;
    report.construction_axes = base.is_some() && spec.plane.is_none();
    let axis = match drawn.axis_line {
        Some(line) => Some(set_axis(reader, profile, line)?),
        None => None,
    };
    for h in base.into_iter().flat_map(|(x, y)| [x, y]).chain(drawn.elements) {
        reader.release(h);
    }
    drawn.collections.release(reader);
    let validation = [Value::Int(spec.validation())];
    let ended = reader.act(Act::Call, profile.into(), "End", &validation, "Profile.End")?;
    let status = integer(&ended, "Profile.End")?;
    let what = "ProfileSet.IsUnderDefined";
    report.under_defined = reader.boolean(opened.set.into(), "IsUnderDefined", what)?;
    Ok(Built { report, axis, status })
}

/// Draw the elements of `spec` in `profile`, and its axis line when it has one.
fn draw_all<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    spec: &SketchSpec,
) -> Result<Drawn, BackendError> {
    let mut collections = Collections::default();
    let mut elements = Vec::with_capacity(spec.elements.len());
    for element in &spec.elements {
        elements.push(collections.draw(reader, profile, element)?);
    }
    let axis_line = match spec.axis {
        Some((a, b)) => {
            let lines = Collections::get(&mut collections.lines, reader, profile, "Lines2d")?;
            let ends = [a.x, a.y, b.x, b.y].map(Value::Float);
            let what = "Lines2d.AddBy2Points (axis)";
            Some(call_object(reader, lines, "AddBy2Points", &ends, what)?)
        }
        None => None,
    };
    Ok(Drawn { collections, elements, axis_line })
}

/// Make `line` the profile's axis of revolution: the `RefAxis` answered; the line is released.
fn set_axis<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    line: Handle,
) -> Result<Handle, BackendError> {
    let what = "Profile.SetAxisOfRevolution";
    let refaxis =
        call_object(reader, profile, "SetAxisOfRevolution", &[Value::Object(line)], what)?;
    reader.release(line);
    Ok(refaxis)
}

/// The base x and y axes of a profile on plane `index`: the other two base planes projected
/// (`Profile.ProjectRefPlane`), told apart by their `Line2d.Angle`. `None` when they cannot be
/// told apart; both projected lines are released then.
pub(super) fn base_axes<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    planes: Handle,
    available: i64,
    index: i64,
) -> Result<Option<(Handle, Handle)>, BackendError> {
    let mut x = None;
    let mut y = None;
    for other in (1..=available.min(3)).filter(|q| *q != index) {
        let plane = call_object(reader, planes, "Item", &[Value::Int(other)], "RefPlanes.Item")?;
        let line = call_object(
            reader,
            profile,
            "ProjectRefPlane",
            &[Value::Object(plane)],
            "Profile.ProjectRefPlane",
        )?;
        reader.release(plane);
        let angle = reader.float(line.into(), "Angle", "Line2d.Angle")?;
        match angle {
            Some(a) if a.sin().abs() < 0.5 && x.is_none() => x = Some(line),
            Some(a) if a.cos().abs() < 0.5 && y.is_none() => y = Some(line),
            _ => reader.release(line),
        }
    }
    match (x, y) {
        (Some(x), Some(y)) => Ok(Some((x, y))),
        (x, y) => {
            for h in [x, y].into_iter().flatten() {
                reader.release(h);
            }
            Ok(None)
        }
    }
}

mod axes;
mod frame;
