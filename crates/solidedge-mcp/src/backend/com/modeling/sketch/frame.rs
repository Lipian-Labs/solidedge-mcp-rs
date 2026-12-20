// SPDX-License-Identifier: MIT OR Apache-2.0
//! The frame of a registered sketch on a plane `se_plane` made (issue 108): where its origin
//! and its x and y axes lie in the part, so the caller can place features against it.
//!
//! Measured on Solid Edge 2026: `Profile.Convert2DCoordinate(x, y, out X, out Y, out Z)` takes
//! a sketch point in metres and gives, through three `VT_R8` by reference, where it lies in
//! the part (metres, part coordinates). The sketch points (0, 0), (1, 0) and (0, 1) give the
//! origin and the points one metre along x and along y; each direction is that point minus
//! the origin.
//!
//! It is read last, after the profile was ended and registered, and only as a check for the
//! caller: a refusal, a busy answer, a timeout or an answer that is not three numbers leaves
//! the frame unknown. Only a lost connection fails the call.

use se_com::automation::{Argument, ByRef, ByRefElement, ByRefKind, Handle, Target, Value};

use crate::backend::BackendError;
use crate::backend::com::{Automation, Reader, degrades, fatal};
use crate::backend::modeling::plane::SketchFrame;

/// The member and its label.
const CONVERT: (&str, &str) = ("Convert2DCoordinate", "Profile.Convert2DCoordinate");
/// The sketch points converted, in metres: the origin, then one metre along x and along y.
const FRAME_POINTS: [(f64, f64); 3] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)];

/// The frame of the sketch whose profile is `profile`; `None` when a point was not answered.
pub(super) fn read_frame<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
) -> Result<Option<SketchFrame>, BackendError> {
    let mut points = [[0.0; 3]; 3];
    for (slot, point) in points.iter_mut().zip(FRAME_POINTS) {
        match convert(reader, profile, point)? {
            Some(converted) => *slot = converted,
            None => return Ok(None),
        }
    }
    let [origin, along_x, along_y] = points;
    Ok(Some(SketchFrame { origin, x: minus(along_x, origin), y: minus(along_y, origin) }))
}

/// `a - b`, component by component.
fn minus([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax - bx, ay - by, az - bz]
}

/// Where the sketch point `(x, y)` lies in the part; `None` when it was refused, not answered
/// in time or not answered as three numbers. Only a lost connection fails.
fn convert<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    (x, y): (f64, f64),
) -> Result<Option<[f64; 3]>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    let out = || {
        let kind = ByRefKind { element: ByRefElement::F64, array: false };
        Argument::ByRef(ByRef { kind, start: None })
    };
    let point = |v: f64| Argument::Value(Value::Float(v));
    let args = [point(x), point(y), out(), out(), out()];
    match reader.auto.call_by_ref(Target::from(profile), CONVERT.0, &args) {
        Ok(answer) => {
            // Nothing here answers objects; any that came are released with the reader.
            reader.track(&answer.value);
            answer.outputs.iter().for_each(|o| reader.track(o));
            Ok(three_numbers(&answer.outputs))
        }
        Err(e) if degrades(&e) => Ok(None),
        Err(e) => match fatal(e, CONVERT.1) {
            lost @ BackendError::Disconnected { .. } => Err(lost),
            _ => Ok(None),
        },
    }
}

/// Outputs that are exactly three numbers.
fn three_numbers(outputs: &[Value]) -> Option<[f64; 3]> {
    match outputs {
        [Value::Float(a), Value::Float(b), Value::Float(c)] => Some([*a, *b, *c]),
        _ => None,
    }
}
