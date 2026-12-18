// SPDX-License-Identifier: MIT OR Apache-2.0
//! Locating a hole's centre: two driving dimensions from the base axes, as a sketch's points
//! are located.
//!
//! # Members used
//!
//! The base axes are the two other base planes projected into the profile (`base_axes` of
//! `sketch`). Then `Profile.Dimensions` (property) and, for each coordinate,
//! `Dimensions.AddDistanceBetweenObjects(axis, x, y, 0.0, false, centre, x, y, 0.0, true)`
//! (method): from the base y axis for the centre's x, from the base x axis for its y. Each new
//! dimension is driven: `MeasurementAxisDirection` and `Constraint` are put to true,
//! `Value`, `StatusOfDimension` and `VariableTableName` read, and `Delete()` called for one
//! that cannot drive. Measured on Solid Edge 2026: changing such a dimension later moves the
//! hole. A centre on an axis cannot take a distance dimension of zero, so that coordinate gets
//! none and is not driven.

use se_com::automation::{Handle, Target, Value};

use super::Site;
use crate::backend::BackendError;
use crate::backend::com::modeling::sketch::base_axes;
use crate::backend::com::modeling::{get_object, refusal};
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::constraints::{DIM_DRIVING, VALUE_TOLERANCE};
use crate::backend::modeling::hole::Located;
use crate::backend::modeling::{Point, TOLERANCE_M};

/// Why no dimension is added when the projected base planes cannot be told apart.
const NO_AXES: &str = "the base axes could not be told apart";

/// One distance dimension to add.
struct Measure {
    /// The base axis measured from.
    axis: Handle,
    /// A point of that axis near the centre.
    along: Point,
    /// The centre (a `Hole2d`).
    point: Handle,
    /// Where the centre is.
    at: Point,
    /// What the dimension must measure, in metres.
    expected: f64,
}

/// Put a driving dimension on each coordinate of `centre` that is not zero.
pub(super) fn locate<A: Automation>(
    reader: &mut Reader<'_, A>,
    site: &Site<'_>,
    (profile, point): (Handle, Handle),
    centre: Point,
) -> Result<(Located, Located), BackendError> {
    let (off_x, off_y) = (centre.x.abs() > TOLERANCE_M, centre.y.abs() > TOLERANCE_M);
    if !off_x && !off_y {
        return Ok((Located::OnAxis, Located::OnAxis));
    }
    let index = i64::from(site.spec.plane);
    let axes = base_axes(reader, profile, site.planes, site.available, index)?;
    let Some((base_x, base_y)) = axes else {
        let open = |off: bool| {
            if off { Located::NotDriven(NO_AXES.to_owned()) } else { Located::OnAxis }
        };
        return Ok((open(off_x), open(off_y)));
    };
    let dims = get_object(reader, profile, "Dimensions", "Profile.Dimensions")?;
    // The centre's x is its distance from the y axis, its y the distance from the x axis.
    let (on_y, on_x) = (Point { x: 0.0, y: centre.y }, Point { x: centre.x, y: 0.0 });
    let across = Measure { axis: base_y, along: on_y, point, at: centre, expected: centre.x.abs() };
    let up = Measure { axis: base_x, along: on_x, point, at: centre, expected: centre.y.abs() };
    let x = if off_x { distance(reader, dims, &across)? } else { Located::OnAxis };
    let y = if off_y { distance(reader, dims, &up)? } else { Located::OnAxis };
    for h in [dims, base_x, base_y] {
        reader.release(h);
    }
    Ok((x, y))
}

/// Add one distance dimension and make it driving. A refusal is recorded, never fatal.
fn distance<A: Automation>(
    reader: &mut Reader<'_, A>,
    dims: Handle,
    m: &Measure,
) -> Result<Located, BackendError> {
    let args = [
        Value::Object(m.axis),
        Value::Float(m.along.x),
        Value::Float(m.along.y),
        Value::Float(0.0),
        Value::Bool(false),
        Value::Object(m.point),
        Value::Float(m.at.x),
        Value::Float(m.at.y),
        Value::Float(0.0),
        Value::Bool(true),
    ];
    let what = "Dimensions.AddDistanceBetweenObjects";
    match reader.act(Act::Call, dims.into(), "AddDistanceBetweenObjects", &args, what) {
        Ok(Value::Object(dim)) => {
            let located = drive(reader, dim, m.expected)?;
            reader.release(dim);
            Ok(located)
        }
        Ok(_) => Ok(Located::NotDriven(format!("{what} returned no dimension"))),
        Err(e) => Ok(Located::NotDriven(refusal(e)?)),
    }
}

/// Put `member` of a dimension to true; the refusal in words when it is refused.
fn switch_on<A: Automation>(
    reader: &mut Reader<'_, A>,
    dim: Target,
    member: &str,
) -> Result<Option<String>, BackendError> {
    let on = [Value::Bool(true)];
    match reader.act(Act::Put, dim, member, &on, &format!("Dimension.{member} (put)")) {
        Ok(_) => Ok(None),
        Err(e) => refusal(e).map(Some),
    }
}

/// Make a new dimension driving (Solid Edge creates it driven). One that does not measure
/// `expected`, or cannot drive, is deleted: driving a wrong measurement would move the hole.
fn drive<A: Automation>(
    reader: &mut Reader<'_, A>,
    dim: Handle,
    expected: f64,
) -> Result<Located, BackendError> {
    let t = Target::from(dim);
    // Measured: without this the distance is taken along the base axis for some points.
    let mut why = switch_on(reader, t, "MeasurementAxisDirection")?;
    let value = reader.float(t, "Value", "Dimension.Value")?;
    if why.is_none() && !value.is_some_and(|v| (v - expected).abs() <= VALUE_TOLERANCE) {
        why = Some(match value {
            Some(v) => format!("it measured {v} m, not the centre's {expected} m"),
            None => "its value could not be read".to_owned(),
        });
    }
    if why.is_none() {
        why = switch_on(reader, t, "Constraint")?.map(|w| format!("it cannot drive: {w}"));
    }
    let status = reader.integer(t, "StatusOfDimension", "Dimension.StatusOfDimension")?;
    if why.is_none() && status != Some(DIM_DRIVING) {
        why = Some(format!("it did not become driving (status {status:?})"));
    }
    let Some(why) = why else {
        let variable = reader.string(t, "VariableTableName", "Dimension.VariableTableName")?;
        return Ok(Located::Driven { variable, value });
    };
    Ok(Located::NotDriven(match reader.act(Act::Call, t, "Delete", &[], "Dimension.Delete") {
        Ok(_) => format!("{why}; its dimension was removed again"),
        Err(e) => format!("{why}; its dimension stays as a reference ({})", refusal(e)?),
    }))
}
