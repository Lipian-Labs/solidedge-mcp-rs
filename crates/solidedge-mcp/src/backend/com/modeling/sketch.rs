// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_sketch`: a profile on a base reference plane with the checked geometry, its relations
//! and dimensions, its axis of revolution, then `Profile.End`; registered when that passes.

use se_com::automation::{Handle, Value};

use super::constrain::{Objects, constrain};
use super::registry::Registry;
use super::{call_object, get_object, integer};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader, view};
use crate::backend::constraints;
use crate::backend::modeling::{Element, MAX_SKETCHES, Needs, SketchDone, SketchSpec};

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

/// Add a profile set to `doc` with one profile on base reference plane `plane` (1-based).
pub(super) fn open_profile<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    plane: u8,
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
    let on = call_object(reader, planes, "Item", &[Value::Int(index)], "RefPlanes.Item")?;
    let plane_name = reader.string(on.into(), "Name", "RefPlane.Name")?;
    let sets = get_object(reader, doc, "ProfileSets", "PartDocument.ProfileSets")?;
    let set = call_object(reader, sets, "Add", &[], "ProfileSets.Add")?;
    reader.release(sets);
    let profiles = get_object(reader, set, "Profiles", "ProfileSet.Profiles")?;
    let profile = call_object(reader, profiles, "Add", &[Value::Object(on)], "Profiles.Add")?;
    reader.release(profiles);
    reader.release(on);
    Ok(Opened { planes, available, plane_name, set, profile })
}

/// Create the sketch `spec` describes in its registered document.
pub(in crate::backend::com) fn sketch<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &SketchSpec,
) -> Result<SketchDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    if registry.sketch_count() >= MAX_SKETCHES {
        return Err(BackendError::Failed {
            cause: format!("this session already holds {MAX_SKETCHES} sketches"),
        });
    }
    let Opened { planes, available, plane_name, set, profile } =
        open_profile(reader, doc, spec.plane)?;
    let index = i64::from(spec.plane);

    let mut c = Collections::default();
    let mut drawn = Vec::with_capacity(spec.elements.len());
    for element in &spec.elements {
        drawn.push(c.draw(reader, profile, element)?);
    }
    let axis_line = match spec.axis {
        Some((a, b)) => {
            let lines = Collections::get(&mut c.lines, reader, profile, "Lines2d")?;
            Some(call_object(
                reader,
                lines,
                "AddBy2Points",
                &[Value::Float(a.x), Value::Float(a.y), Value::Float(b.x), Value::Float(b.y)],
                "Lines2d.AddBy2Points (axis)",
            )?)
        }
        None => None,
    };
    let plan = constraints::plan(spec);
    let base = if plan.needs_base() {
        base_axes(reader, profile, planes, available, index)?
    } else {
        None
    };
    reader.release(planes);
    let objects = Objects { drawn: &drawn, axis: axis_line, base };
    let mut report = constrain(reader, profile, &plan, &objects, spec)?;
    let axis = match axis_line {
        Some(line) => {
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
    if let Some((x, y)) = base {
        reader.release(x);
        reader.release(y);
    }
    for h in drawn.into_iter().chain([c.lines, c.arcs, c.circles].into_iter().flatten()) {
        reader.release(h);
    }
    let validation = spec.validation();
    let status = integer(
        &reader.act(Act::Call, profile.into(), "End", &[Value::Int(validation)], "Profile.End")?,
        "Profile.End",
    )?;
    report.under_defined =
        reader.boolean(set.into(), "IsUnderDefined", "ProfileSet.IsUnderDefined")?;
    reader.release(set);
    view::frame(reader, doc)?;
    let id = if status == 0 {
        reader.keep(profile);
        if let Some(h) = axis {
            reader.keep(h);
        }
        let id = registry.add_sketch(spec.document, profile, axis);
        registry.note_section(id, spec.plane, spec.loops);
        Some(id)
    } else {
        None
    };
    Ok(SketchDone {
        id,
        plane_name,
        elements: spec.elements.len(),
        constraints: report,
        axis: axis.is_some(),
        validation,
        status,
    })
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
