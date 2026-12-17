// SPDX-License-Identifier: MIT OR Apache-2.0
//! Adding a sketch's planned relations and dimensions to its profile, and making each new
//! dimension driving or removing it again.

use se_com::automation::{Handle, Target, Value};

use super::naming::name_dimension;
use super::{get_object, refusal};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::constraints::{
    self, ConstraintPlan, ConstraintReport, Dimension, DimensionDone, Ref, Relation,
};
use crate::backend::modeling::{Point, SketchSpec};
use crate::backend::variable_set::{NameDone, unplanned};

/// The objects a plan's references name.
pub(super) struct Objects<'a> {
    /// The drawn elements, in the sketch's order.
    pub(super) drawn: &'a [Handle],
    /// The axis of revolution line, when drawn.
    pub(super) axis: Option<Handle>,
    /// The base x and y axes, when found.
    pub(super) base: Option<(Handle, Handle)>,
}

impl Objects<'_> {
    fn get(&self, r: Ref) -> Option<Handle> {
        match r {
            Ref::Element(i) => self.drawn.get(i).copied(),
            Ref::Axis => self.axis,
            Ref::BaseX => self.base.map(|(x, _)| x),
            Ref::BaseY => self.base.map(|(_, y)| y),
        }
    }
}

/// Add the plan's relations and dimensions; a refused one is reported, never fatal.
pub(super) fn constrain<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    plan: &ConstraintPlan,
    objects: &Objects<'_>,
    spec: &SketchSpec,
) -> Result<ConstraintReport, BackendError> {
    let mut report = ConstraintReport { free: plan.free.clone(), ..ConstraintReport::default() };
    let missing = |r: Ref| format!("{} is not available", r.label());
    if !plan.relations.is_empty() {
        let relations = get_object(reader, profile, "Relations2d", "Profile.Relations2d")?;
        for relation in &plan.relations {
            let label = relation.label(spec);
            let o = |r: Ref| objects.get(r).map(Value::Object).ok_or_else(|| missing(r));
            let call: Result<(&str, Vec<Value>), String> = (|| {
                Ok(match *relation {
                    Relation::Keypoint(a, ka, b, kb) => {
                        ("AddKeypoint", vec![o(a)?, Value::Int(ka), o(b)?, Value::Int(kb)])
                    }
                    Relation::Horizontal(a) => ("AddHorizontal", vec![o(a)?]),
                    Relation::Vertical(a) => ("AddVertical", vec![o(a)?]),
                    Relation::Parallel(a, b) => ("AddParallel", vec![o(a)?, o(b)?]),
                    Relation::Perpendicular(a, b) => ("AddPerpendicular", vec![o(a)?, o(b)?]),
                    Relation::Concentric(a, b) => ("AddConcentric", vec![o(a)?, o(b)?]),
                    Relation::Tangent(a, b) => ("AddTangent", vec![o(a)?, o(b)?]),
                    Relation::Equal(a, b) => ("AddEqual", vec![o(a)?, o(b)?]),
                    Relation::PointOn(a, k, on) => {
                        ("AddPointOn", vec![o(a)?, Value::Int(k), o(on)?])
                    }
                    Relation::Colinear(a, b) => ("AddColinear", vec![o(a)?, o(b)?]),
                })
            })();
            let (member, args) = match call {
                Ok(c) => c,
                Err(why) => {
                    report.relations_refused.push((label, why));
                    continue;
                }
            };
            let what = format!("Relations2d.{member}");
            match reader.act(Act::Call, relations.into(), member, &args, &what) {
                Ok(value) => {
                    if let Value::Object(h) = value {
                        reader.release(h);
                    }
                    report.relations.push(label);
                }
                Err(e) => report.relations_refused.push((label, refusal(e)?)),
            }
        }
        reader.release(relations);
    }
    let mut names = Vec::new();
    if !plan.dimensions.is_empty() {
        let dimensions = get_object(reader, profile, "Dimensions", "Profile.Dimensions")?;
        for dimension in &plan.dimensions {
            let label = dimension.label();
            let o = |r: Ref| objects.get(r).map(Value::Object).ok_or_else(|| missing(r));
            let pt = |p: Point| [Value::Float(p.x), Value::Float(p.y), Value::Float(0.0)];
            let call: Result<(&str, Vec<Value>), String> = (|| {
                Ok(match *dimension {
                    Dimension::Length(a) => ("AddLength", vec![o(a)?]),
                    Dimension::Diameter(a) => ("AddCircularDiameter", vec![o(a)?]),
                    Dimension::Radius(a) => ("AddRadius", vec![o(a)?]),
                    Dimension::Distance { base, along, to, at } => {
                        let mut args = vec![o(base)?];
                        args.extend(pt(along));
                        args.push(Value::Bool(false));
                        args.push(o(to)?);
                        args.extend(pt(at));
                        args.push(Value::Bool(true));
                        ("AddDistanceBetweenObjects", args)
                    }
                    Dimension::Angle { along, to, at } => {
                        let mut args = vec![o(Ref::BaseX)?];
                        args.extend(pt(along));
                        args.push(Value::Bool(false));
                        args.push(o(to)?);
                        args.extend(pt(at));
                        args.push(Value::Bool(false));
                        ("AddAngleBetweenObjects", args)
                    }
                })
            })();
            let (member, args) = match call {
                Ok(c) => c,
                Err(why) => {
                    report.dimensions_refused.push((label, why));
                    continue;
                }
            };
            let what = format!("Dimensions.{member}");
            match reader.act(Act::Call, dimensions.into(), member, &args, &what) {
                Ok(Value::Object(dim)) => match drive(reader, dim, dimension, spec, &mut names)? {
                    Ok((variable, status, value)) => {
                        report.dimensions.push(DimensionDone { label, variable, status, value });
                    }
                    Err(why) => report.dimensions_refused.push((label, why)),
                },
                Ok(_) => {
                    report.dimensions_refused.push((label, format!("{what} returned no dimension")))
                }
                Err(e) => report.dimensions_refused.push((label, refusal(e)?)),
            }
        }
        reader.release(dimensions);
    }
    report.names = not_named(spec, plan, &report, names);
    Ok(report)
}

/// The names given, followed by every name asked for that was not reached, with the reason.
fn not_named(
    spec: &SketchSpec,
    plan: &ConstraintPlan,
    report: &ConstraintReport,
    mut names: Vec<NameDone>,
) -> Vec<NameDone> {
    for asked in &spec.names {
        let label = asked.label();
        if names.iter().any(|n| n.label == label) {
            continue;
        }
        let why = match unplanned(spec, plan, asked) {
            Some(why) => why,
            None => match report.dimensions_refused.iter().find(|(l, _)| *l == label) {
                Some((_, why)) => format!("its dimension was not added: {why}"),
                None => "its dimension was not added".to_owned(),
            },
        };
        names.push(NameDone {
            label,
            name: asked.name.clone(),
            formula: asked.formula.clone(),
            outcome: Err(why),
        });
    }
    names
}

/// A driving dimension's variable name, status and value; or why it was removed.
type Driven = Result<(Option<String>, Option<i64>, Option<f64>), String>;

/// Make a new dimension driving (Solid Edge creates it driven) and release it. One that does
/// not measure what was drawn, or that cannot drive because the sketch already fixes it, is
/// deleted: driving a wrong measurement would move the geometry.
fn drive<A: Automation>(
    reader: &mut Reader<'_, A>,
    dim: Handle,
    dimension: &Dimension,
    spec: &SketchSpec,
    names: &mut Vec<NameDone>,
) -> Result<Driven, BackendError> {
    let t = Target::from(dim);
    let mut why = None;
    if matches!(dimension, Dimension::Distance { .. }) {
        // Measured: without this the distance is taken along the base axis for some points.
        let set = reader.act(
            Act::Put,
            t,
            "MeasurementAxisDirection",
            &[Value::Bool(true)],
            "Dimension.MeasurementAxisDirection (put)",
        );
        if let Err(e) = set {
            why = Some(refusal(e)?);
        }
    }
    let value = reader.float(t, "Value", "Dimension.Value")?;
    if why.is_none() && !value.is_some_and(|v| dimension.measures(spec, v)) {
        why = Some(match value {
            Some(v) => format!("it measured {v}, not the drawn size"),
            None => "its value could not be read".to_owned(),
        });
    }
    if why.is_none() {
        let set = reader.act(
            Act::Put,
            t,
            "Constraint",
            &[Value::Bool(true)],
            "Dimension.Constraint (put)",
        );
        if let Err(e) = set {
            why = Some(format!("it cannot drive: {}", refusal(e)?));
        }
    }
    let status = reader.integer(t, "StatusOfDimension", "Dimension.StatusOfDimension")?;
    if why.is_none() && status != Some(constraints::DIM_DRIVING) {
        why = Some(format!("it did not become driving (status {status:?})"));
    }
    let outcome = match why {
        None => {
            // Named once driving, so the name and formula hold the size the caller drew.
            if let Some(asked) = spec.names.iter().find(|n| n.names(dimension)) {
                names.push(name_dimension(reader, dim, asked, value)?);
            }
            let variable = reader.string(t, "VariableTableName", "Dimension.VariableTableName")?;
            Ok((variable, status, value))
        }
        Some(why) => match reader.act(Act::Call, t, "Delete", &[], "Dimension.Delete") {
            Ok(_) => Err(format!("{why}; removed again")),
            Err(e) => {
                Err(format!("{why}; it stays in the sketch as a reference ({})", refusal(e)?))
            }
        },
    };
    reader.release(dim);
    Ok(outcome)
}
