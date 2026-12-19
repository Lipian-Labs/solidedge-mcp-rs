// SPDX-License-Identifier: MIT OR Apache-2.0
//! The options of one hole's data that `HoleDataCollection.Add` cannot take: put and called
//! on the hole data before any profile or feature uses it.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026. Lengths are metres, angles degrees. Properties put, each only
//! when it was asked for:
//!
//! - `HeadClearance`: the depth of a counterdrill's recess. Solid Edge takes it from here
//!   (12.7 mm by default) and ignores the depth given to `Add` for this type;
//! - `VBottomDimType`: 145 when the depth of a V-bottomed hole is measured to where the cone
//!   starts, 146 when it is measured to the cone's tip;
//! - `ThreadDiameterOption`: the diameter a tapped hole is cut at, 0 the tap drill diameter, 1
//!   the minor diameter, 2 the nominal one. It must be put after the thread size, so a tapped
//!   hole's options are put once its thread is (see `thread`).
//!
//! Methods called, each only when it was asked for:
//!
//! - `SetStartChamfer(1, setback, angle)`, `SetEndChamfer(1, setback, angle)` and
//!   `SetNeckChamfer(1, setback, angle)`: the first argument, a long, turns the chamfer on;
//! - `SetPhysicalThreadClearance(1, clearance)`: the clearance of a modelled thread as a
//!   length (1; the percentage form is not offered).
//!
//! None of these is read back: the volume the hole removes shows them.
//!
//! The tolerances on the hole's sizes are put last, after the calls: see `tolerance`.

use se_com::automation::{Handle, Value};

use super::tolerance::put_tolerances;
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::hole::options::{CHAMFER_ON, THREAD_CLEARANCE_ABSOLUTE};
use crate::backend::modeling::hole::{ChamferAt, HoleKind, HoleOptions, HoleSpec};

/// Put the options of `spec` on its hole data `data`: the properties first, then the calls,
/// then the tolerances. Nothing is sent for a hole without options.
pub(super) fn put_options<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    spec: &HoleSpec,
) -> Result<(), BackendError> {
    for (member, value) in puts(spec) {
        let what = format!("HoleData.{member} (put)");
        reader.act(Act::Put, data.into(), member, &[value], &what)?;
    }
    for (member, arguments) in calls(&spec.options) {
        let what = format!("HoleData.{member}");
        reader.act(Act::Call, data.into(), member, &arguments, &what)?;
    }
    put_tolerances(reader, data, spec)
}

/// The members to put on the hole data of `spec`, in order.
fn puts(spec: &HoleSpec) -> Vec<(&'static str, Value)> {
    let mut all = Vec::new();
    if let HoleKind::Counterdrill { depth, .. } = spec.shape.kind {
        all.push(("HeadClearance", Value::Float(depth)));
    }
    if let Some(depth_to) = spec.options.depth_to {
        all.push(("VBottomDimType", Value::Int(depth_to.constant())));
    }
    if let Some(cut) = spec.options.cut_diameter {
        all.push(("ThreadDiameterOption", Value::Int(cut.constant())));
    }
    all
}

/// The hole data method that sets the chamfer `at`.
fn chamfer_method(at: ChamferAt) -> &'static str {
    match at {
        ChamferAt::Start => "SetStartChamfer",
        ChamferAt::End => "SetEndChamfer",
        ChamferAt::Neck => "SetNeckChamfer",
    }
}

/// The methods to call on the hole data for `options`, with their arguments, in order.
fn calls(options: &HoleOptions) -> Vec<(&'static str, Vec<Value>)> {
    let mut all = Vec::new();
    for (at, chamfer) in options.chamfers() {
        let (setback, angle) = (Value::Float(chamfer.setback), Value::Float(chamfer.angle_deg));
        all.push((chamfer_method(at), vec![Value::Int(CHAMFER_ON), setback, angle]));
    }
    if let Some(clearance) = options.thread_clearance {
        let absolute = Value::Int(THREAD_CLEARANCE_ABSOLUTE);
        all.push(("SetPhysicalThreadClearance", vec![absolute, Value::Float(clearance)]));
    }
    all
}
