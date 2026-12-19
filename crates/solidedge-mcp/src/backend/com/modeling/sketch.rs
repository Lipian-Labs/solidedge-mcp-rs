// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_sketch`: a profile on a base reference plane, or on a plane `se_plane` made, with the
//! checked geometry, its relations and dimensions, its axis of revolution, then `Profile.End`;
//! registered when that passes. A sketch that fails, or whose profile `Profile.End` refuses,
//! deletes its profile set again.

use se_com::automation::{Handle, Value};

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

/// Add a profile set to `doc` with one profile on base reference plane `plane` (1-based). A
/// failure after the profile set was added deletes it again (see `unfinished`).
pub(super) fn open_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    plane: u8,
) -> Result<Opened, BackendError> {
    open_profile_on(reader, doc, (plane, None))
}

/// As [`open_profile`], on the plane `made` when one is given: the kept handle of a plane
/// `se_plane` made, parallel to base reference plane `plane`. That handle stays with the
/// registry and is not released here.
pub(super) fn open_profile_on<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    (plane, made): (u8, Option<Handle>),
) -> Result<Opened, BackendError> {
    let planes = get_object(reader, doc, "RefPlanes", "PartDocument.RefPlanes")?;
    let available = integer(
        &reader.act(Act::Get, planes.into(), "Count", &[], "RefPlanes.Count")?,
        "RefPlanes.Count",
    )?;
    let index = i64::from(plane);
    if index > available {
        return Err(BackendError::NotFound {
            what: format!("reference plane {index} (the document has {available})"),
        });
    }
    let on = match made {
        Some(kept) => kept,
        None => call_object(reader, planes, "Item", &[Value::Int(index)], "RefPlanes.Item")?,
    };
    let plane_name = reader.string(on.into(), "Name", "RefPlane.Name")?;
    let sets = get_object(reader, doc, "ProfileSets", "PartDocument.ProfileSets")?;
    let set = call_object(reader, sets, "Add", &[], "ProfileSets.Add")?;
    reader.release(sets);
    let profile = match first_profile(reader, set, on) {
        Ok(profile) => profile,
        Err(e) => return Err(abandon(reader, set, e)),
    };
    if made.is_none() {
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
    let made = match spec.on {
        Some(id) => Some(registry.plane(id, spec.document)?.handle),
        None => None,
    };
    let opened = open_profile_on(reader, doc, (spec.plane, made))?;
    let built = build(reader, &opened, spec);
    let built = match built.and_then(|b| view::frame(reader, doc).map(|_| b)) {
        Ok(built) => built,
        Err(e) => return Err(abandon(reader, opened.set, e)),
    };
    let leftover = (built.status != 0).then(|| remove_set(reader, opened.set));
    reader.release(opened.set);
    let ended = (spec, opened.profile, built.axis);
    let id = (built.status == 0).then(|| register(reader, registry, ended));
    Ok(SketchDone {
        id,
        plane_name: opened.plane_name,
        elements: spec.elements.len(),
        constraints: built.report,
        axis: built.axis.is_some(),
        validation: spec.validation(),
        status: built.status,
        leftover,
    })
}

/// Register a valid sketch: its profile and axis are kept past the call.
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
    registry.note_section(id, spec.plane, spec.loops);
    id
}

/// Draw, constrain and end the profile of `opened`, and read whether it is under-defined.
fn build<A: Automation>(
    reader: &mut Reader<'_, A>,
    opened: &Opened,
    spec: &SketchSpec,
) -> Result<Built, BackendError> {
    let profile = opened.profile;
    let drawn = draw_all(reader, profile, spec)?;
    let plan = constraints::plan(spec);
    let base = if plan.needs_base() {
        let index = i64::from(spec.plane);
        base_axes(reader, profile, opened.planes, opened.available, index)?
    } else {
        None
    };
    reader.release(opened.planes);
    let objects = Objects { drawn: &drawn.elements, axis: drawn.axis_line, base };
    let mut report = constrain(reader, profile, &plan, &objects, spec)?;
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
