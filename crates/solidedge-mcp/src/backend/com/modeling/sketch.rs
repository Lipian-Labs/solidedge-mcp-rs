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
use crate::backend::modeling::{Element, MAX_SKETCHES, SketchDone, SketchSpec};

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

/// Create the sketch `spec` describes in its registered document.
pub(in crate::backend::com) fn sketch<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &SketchSpec,
) -> Result<SketchDone, BackendError> {
    let doc = registry.doc(spec.document)?;
    if registry.sketch_count() >= MAX_SKETCHES {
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
    let plane_name = reader.string(plane.into(), "Name", "RefPlane.Name")?;
    let sets = get_object(reader, doc, "ProfileSets", "PartDocument.ProfileSets")?;
    let set = call_object(reader, sets, "Add", &[], "ProfileSets.Add")?;
    reader.release(sets);
    let profiles = get_object(reader, set, "Profiles", "ProfileSet.Profiles")?;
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
        Some(registry.add_sketch(spec.document, profile, axis))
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
