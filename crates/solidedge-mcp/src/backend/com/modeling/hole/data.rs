// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hole data of one hole: added to the document's collection, then read back and compared
//! with what was asked before any feature uses it.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026. `HoleDataCollection.Add(type, diameter, ...)` (method):
//!
//! - simple: `Add(33, diameter)`;
//! - counterbore: `Add(34, diameter, counterbore diameter, counterbore depth)`;
//! - countersink: `Add(35, diameter, 0.0, 0.0, countersink diameter, countersink angle)`. The
//!   angle is in degrees. The two counterbore arguments must be sent as `0.0`: when they are
//!   left out the countersink values are ignored and saved defaults are used;
//! - counterdrill: `Add(36, diameter, recess diameter, recess depth, 0.0, cone angle)`. The
//!   `0.0` stands for the countersink diameter, which this type does not use. Solid Edge
//!   ignores the recess depth given here: it takes it from `HeadClearance` (12.7 mm by
//!   default), which is put afterwards (see `options`) and read back in its place.
//!
//! A V bottom is set afterwards by putting `HoleData.BottomAngle` (degrees). Read back:
//! `HoleType`, `HoleDiameter`, `CounterboreDiameter`, `CounterboreDepth`,
//! `CountersinkDiameter`, `CountersinkAngle`, `HeadClearance` and `BottomAngle` (properties),
//! each only when it was asked for. Such hole data is never deleted.
//!
//! What `Add` cannot take (chamfers, what the depth is measured to, tolerances) is put before
//! the check: see `options` and `tolerance`. A fit class Solid Edge does not know is refused
//! there and its hole data deleted again.
//!
//! A tapped hole is `Add(33, diameter)` too, then its thread is set and read back instead (see
//! `thread`); its hole data is deleted again when the thread is refused.
//!
//! A tapered hole is `Add(33, diameter)` as well, then its taper is put (see `taper`), before
//! the options; `Taper` is read back with the sizes, and the treatment, the method and the
//! end the diameter is at next to `HoleType`.

use std::fmt::Display;

use se_com::automation::{Handle, Target, Value};

use super::options::put_options;
use super::taper::{put_taper, taper_differences};
use super::thread::tap;
use super::tolerance::read_fit;
use crate::backend::BackendError;
use crate::backend::com::modeling::call_object;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::hole::thread::TAPPED_ADD_DIAMETER_M;
use crate::backend::modeling::hole::{
    FitRead, HoleExtent, HoleKind, HoleShape, HoleSpec, ThreadRead,
};

/// How far a length read back may be from the one asked, in metres.
const LENGTH_TOLERANCE_M: f64 = 1e-9;
/// How far an angle read back may be from the one asked, in degrees.
const ANGLE_TOLERANCE_DEG: f64 = 1e-6;
/// How far a taper read back may be from the one asked: degrees, or a ratio.
const TAPER_TOLERANCE: f64 = 1e-6;

/// One number to read back: the member, what was asked, and the tolerance.
type Asked = (&'static str, f64, f64);

/// What new hole data read back beside its sizes.
#[derive(Debug)]
pub(super) struct DataRead {
    /// A tapped hole's thread.
    pub(super) thread: Option<ThreadRead>,
    /// The limits of a fit class on the hole's diameter.
    pub(super) fit: Option<FitRead>,
}

/// Add the hole data of `spec`'s shape, set its V bottom, a tapered hole's taper and its
/// options, and check what Solid Edge made of it; for a tapped hole, set its thread (and its
/// options with it) and answer what was read back; for a fit class, the limits read back.
pub(super) fn hole_data<A: Automation>(
    reader: &mut Reader<'_, A>,
    datas: Handle,
    spec: &HoleSpec,
) -> Result<(Handle, DataRead), BackendError> {
    let shape = &spec.shape;
    let data = call_object(reader, datas, "Add", &add_args(shape), "HoleDataCollection.Add")?;
    if let HoleExtent::Finite { bottom_angle_deg: Some(angle), .. } = shape.extent {
        let angle = [Value::Float(angle)];
        reader.act(Act::Put, data.into(), "BottomAngle", &angle, "HoleData.BottomAngle (put)")?;
    }
    if let HoleKind::Tapped(thread) = &shape.kind {
        let thread = Some(tap(reader, data, (spec, thread))?);
        return Ok((data, DataRead { thread, fit: None }));
    }
    if let HoleKind::Tapered(taper) = shape.kind {
        put_taper(reader, data, taper).map_err(unused)?;
    }
    put_options(reader, data, spec).map_err(unused)?;
    let fit = read_fit(reader, data, spec)?;
    verify(reader, data, shape)?;
    Ok((data, DataRead { thread: None, fit }))
}

/// Adds to a refused option that no hole was added and that its hole data stays; errors
/// about the connection pass unchanged.
fn unused(error: BackendError) -> BackendError {
    let BackendError::Failed { cause } = error else {
        return error;
    };
    let cause = format!(
        "{}, so no hole was added at this centre; the unused hole data stays in the document",
        cause.trim_end_matches('.')
    );
    BackendError::Failed { cause }
}

/// The arguments of `HoleDataCollection.Add` for `shape`.
fn add_args(shape: &HoleShape) -> Vec<Value> {
    let kind = Value::Int(shape.kind.type_number());
    let hole = Value::Float(shape.diameter);
    match shape.kind {
        // The taper put afterwards makes a tapered hole of a regular one.
        HoleKind::Simple | HoleKind::Tapered(_) => vec![kind, hole],
        // The thread size put afterwards replaces the diameter.
        HoleKind::Tapped(_) => vec![kind, Value::Float(TAPPED_ADD_DIAMETER_M)],
        HoleKind::Counterbore { diameter, depth } => {
            vec![kind, hole, Value::Float(diameter), Value::Float(depth)]
        }
        // The two zeros stand for the counterbore; without them the countersink is ignored.
        HoleKind::Countersink { diameter, angle_deg } => vec![
            kind,
            hole,
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(diameter),
            Value::Float(angle_deg),
        ],
        // The zero stands for the countersink diameter, which a counterdrill does not use.
        HoleKind::Counterdrill { diameter, depth, angle_deg } => vec![
            kind,
            hole,
            Value::Float(diameter),
            Value::Float(depth),
            Value::Float(0.0),
            Value::Float(angle_deg),
        ],
    }
}

/// The numbers of `shape` to read back.
fn asked(shape: &HoleShape) -> Vec<Asked> {
    let mut all = vec![("HoleDiameter", shape.diameter, LENGTH_TOLERANCE_M)];
    match shape.kind {
        HoleKind::Simple | HoleKind::Tapped(_) => {}
        HoleKind::Tapered(taper) => all.push(("Taper", taper.by.value(), TAPER_TOLERANCE)),
        HoleKind::Counterbore { diameter, depth } => {
            all.push(("CounterboreDiameter", diameter, LENGTH_TOLERANCE_M));
            all.push(("CounterboreDepth", depth, LENGTH_TOLERANCE_M));
        }
        HoleKind::Countersink { diameter, angle_deg } => {
            all.push(("CountersinkDiameter", diameter, LENGTH_TOLERANCE_M));
            all.push(("CountersinkAngle", angle_deg, ANGLE_TOLERANCE_DEG));
        }
        // The recess's depth is held by `HeadClearance`, not by `CounterboreDepth`.
        HoleKind::Counterdrill { diameter, depth, angle_deg } => {
            all.push(("CounterboreDiameter", diameter, LENGTH_TOLERANCE_M));
            all.push(("HeadClearance", depth, LENGTH_TOLERANCE_M));
            all.push(("CountersinkAngle", angle_deg, ANGLE_TOLERANCE_DEG));
        }
    }
    if let HoleExtent::Finite { bottom_angle_deg: Some(angle), .. } = shape.extent {
        all.push(("BottomAngle", angle, ANGLE_TOLERANCE_DEG));
    }
    all
}

/// A value read back, or that it was not answered.
pub(super) fn shown<T: Display>(value: Option<T>) -> String {
    value.map_or_else(|| "not answered".to_owned(), |v| v.to_string())
}

/// Compare the new hole data with `shape`. A difference is an error: a hole made from it
/// would not be the hole that was asked for.
fn verify<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    shape: &HoleShape,
) -> Result<(), BackendError> {
    let t = Target::from(data);
    let mut wrong = Vec::new();
    let kind = reader.integer(t, "HoleType", "HoleData.HoleType")?;
    let kind_asked = shape.kind.type_number();
    if kind != Some(kind_asked) {
        wrong.push(format!("HoleType is {}, asked {kind_asked}", shown(kind)));
    }
    wrong.extend(taper_differences(reader, data, shape)?);
    for (member, asked, tolerance) in asked(shape) {
        let read = reader.float(t, member, &format!("HoleData.{member}"))?;
        if !read.is_some_and(|v| (v - asked).abs() <= tolerance) {
            wrong.push(format!("{member} is {}, asked {asked}", shown(read)));
        }
    }
    if wrong.is_empty() {
        return Ok(());
    }
    Err(BackendError::Failed {
        cause: format!(
            "the hole data Solid Edge made does not hold what was asked ({}; metres and \
             degrees), so no hole was added at this centre; the unused hole data stays in the \
             document",
            wrong.join("; ")
        ),
    })
}
