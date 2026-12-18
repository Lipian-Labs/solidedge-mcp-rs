// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tolerances of one hole's data: put on the hole data with its other options, before any
//! profile or feature uses it, and a fit class read back.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026. The hole data has one group of tolerance members per size; the
//! member names of the groups driven here are in `members`. Lengths are metres. For each
//! tolerance asked for, in this order:
//!
//! - the group's applied member (a long, 1): the tolerance is on;
//! - the group's type member: 1 for two deviations, 0 for a fit class;
//! - two deviations: the group's upper and lower unit tolerance members (signed);
//! - a fit class, on the hole's diameter only: the hole class name and, when given, the shaft
//!   class name (text). The shaft class is stored and changes nothing in the limits.
//!
//! A counterdrill's wide part takes its depth from the head clearance, so its depth tolerance
//! goes to that group.
//!
//! Solid Edge checks nothing here and raises no error: a fit class it does not know for the
//! diameter reads back as an empty name with limits of 0. So after the puts of a fit the hole
//! class name is read back and must be the one asked for; otherwise the call is refused and
//! the unused hole data deleted again. Then the two limits of the class (read-only) are read
//! for the answer. A unit tolerance reads back as put and is not read back here; the solid
//! does not change with any tolerance.

use se_com::automation::{Handle, Target, Value};

use super::thread::drop_data;
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::hole::tolerance::{
    TOLERANCE_APPLIED, TOLERANCE_BY_FIT, TOLERANCE_BY_UNIT,
};
use crate::backend::modeling::hole::{Fit, FitRead, HoleSpec, Tolerance, ToleranceGroup, in_units};

/// The hole data member that holds the hole's fit class.
const HOLE_CLASS: &str = "HoleDiameterToleranceHoleClassName";
/// The hole data member that holds the fit class of the shaft that goes into the hole.
const SHAFT_CLASS: &str = "HoleDiameterToleranceShaftClassName";

/// The members of one group that a tolerance puts.
struct Members {
    /// Whether the tolerance is on.
    applied: &'static str,
    /// Whether it is a fit class or two deviations.
    kind: &'static str,
    /// The upper deviation.
    upper: &'static str,
    /// The lower deviation.
    lower: &'static str,
}

/// The members of `group`, each name written out whole.
fn members(group: ToleranceGroup) -> Members {
    match group {
        ToleranceGroup::HoleDiameter => Members {
            applied: "IsHoleDiameterToleranceApplied",
            kind: "HoleDiameterToleranceType",
            upper: "HoleDiameterUnitToleranceUpper",
            lower: "HoleDiameterUnitToleranceLower",
        },
        ToleranceGroup::HoleDepth => Members {
            applied: "IsHoleDepthToleranceApplied",
            kind: "HoleDepthToleranceType",
            upper: "HoleDepthUnitToleranceUpper",
            lower: "HoleDepthUnitToleranceLower",
        },
        ToleranceGroup::CounterBoreDiameter => Members {
            applied: "IsCounterBoreDiameterToleranceApplied",
            kind: "CounterBoreDiameterToleranceType",
            upper: "CounterBoreDiameterUnitToleranceUpper",
            lower: "CounterBoreDiameterUnitToleranceLower",
        },
        ToleranceGroup::CounterBoreDepth => Members {
            applied: "IsCounterBoreDepthToleranceApplied",
            kind: "CounterBoreDepthToleranceType",
            upper: "CounterBoreDepthUnitToleranceUpper",
            lower: "CounterBoreDepthUnitToleranceLower",
        },
        ToleranceGroup::CounterSinkDiameter => Members {
            applied: "IsCounterSinkDiameterToleranceApplied",
            kind: "CounterSinkDiameterToleranceType",
            upper: "CounterSinkDiameterUnitToleranceUpper",
            lower: "CounterSinkDiameterUnitToleranceLower",
        },
        ToleranceGroup::HeadClearance => Members {
            applied: "IsHeadClearanceToleranceApplied",
            kind: "HeadClearanceToleranceType",
            upper: "HeadClearanceUnitToleranceUpper",
            lower: "HeadClearanceUnitToleranceLower",
        },
    }
}

/// Put the tolerances of `spec` on its hole data `data`, group by group. Nothing is sent for a
/// hole without tolerances.
pub(super) fn put_tolerances<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    spec: &HoleSpec,
) -> Result<(), BackendError> {
    for (member, value) in puts(spec) {
        let what = format!("HoleData.{member} (put)");
        reader.act(Act::Put, data.into(), member, &[value], &what)?;
    }
    Ok(())
}

/// The members to put on the hole data for the tolerances of `spec`, in order: per tolerance
/// that it is on, its type, then its deviations or its class names.
fn puts(spec: &HoleSpec) -> Vec<(&'static str, Value)> {
    let mut all = Vec::new();
    for (of, tolerance) in spec.options.tolerances.given() {
        let group = members(of.group(&spec.shape.kind));
        all.push((group.applied, Value::Int(TOLERANCE_APPLIED)));
        match tolerance {
            Tolerance::Unit(deviations) => {
                all.push((group.kind, Value::Int(TOLERANCE_BY_UNIT)));
                all.push((group.upper, Value::Float(deviations.upper)));
                all.push((group.lower, Value::Float(deviations.lower)));
            }
            Tolerance::Fit(fit) => {
                all.push((group.kind, Value::Int(TOLERANCE_BY_FIT)));
                all.push((HOLE_CLASS, Value::Str(fit.hole.as_str().to_owned())));
                if let Some(shaft) = fit.shaft {
                    all.push((SHAFT_CLASS, Value::Str(shaft.as_str().to_owned())));
                }
            }
        }
    }
    all
}

/// For a hole with a fit class on its diameter: read the class name back from `data` and,
/// when it is the one asked for, the limits Solid Edge gives for it. A name that differs
/// deletes `data` again and is an error that says so. `None` for a hole without a fit.
pub(super) fn read_fit<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    spec: &HoleSpec,
) -> Result<Option<FitRead>, BackendError> {
    let Some(fit) = spec.options.tolerances.fit() else {
        return Ok(None);
    };
    let t = Target::from(data);
    let name = reader.string(t, HOLE_CLASS, "HoleData.HoleDiameterToleranceHoleClassName")?;
    if name.as_deref() != Some(fit.hole.as_str()) {
        let cause = unknown_class(spec, fit, name.as_deref());
        return Err(drop_data(reader, data, cause));
    }
    let what = "HoleData.HoleDiameterToleranceHoleClassUpper";
    let upper = reader.float(t, "HoleDiameterToleranceHoleClassUpper", what)?;
    let what = "HoleData.HoleDiameterToleranceHoleClassLower";
    let lower = reader.float(t, "HoleDiameterToleranceHoleClassLower", what)?;
    Ok(Some(FitRead { upper, lower }))
}

/// Why the fit class of `fit` is refused: its name read back as `read`, not as asked. The
/// class names asked for hold letters and digits only, so they are shown as they are.
fn unknown_class(spec: &HoleSpec, fit: Fit, read: Option<&str>) -> String {
    let read = match read {
        Some("") => "empty".to_owned(),
        Some(_) => "as another name".to_owned(),
        None => "as no text".to_owned(),
    };
    format!(
        "Solid Edge does not know the fit class \"{}\" for a hole diameter of {}: it raised no \
         error, and the class name read back {read}. Give a fit class Solid Edge has for this \
         diameter (e.g. \"H7\"), or `upper` and `lower` in its place",
        fit.hole,
        in_units(spec.shape.diameter, spec.units)
    )
}
