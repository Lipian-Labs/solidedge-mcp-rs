// SPDX-License-Identifier: MIT OR Apache-2.0
//! The taper of a tapered hole's data: put on the hole data before any profile or feature uses
//! it, and read back with the hole's sizes.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026, on hole data from `HoleDataCollection.Add(33, diameter)` (a
//! regular hole: tapered is a treatment, not a hole type; the types are 33 to 36 only, and
//! asking for 38 gives a counterdrill without an error). Properties put, in this order:
//!
//! - `TreatmentType` (38, tapered);
//! - `TaperMethod`: 45 when the taper is an angle, 46 when it is a ratio;
//! - `Taper`: the angle between the wall and the axis in degrees (per side), or the change of
//!   the radius per unit of depth;
//! - `TaperDimType`: 147 when the hole's diameter is at the top, 148 when it is at the bottom
//!   (Solid Edge's own choice).
//!
//! All four read back as put, and are checked with the hole's other sizes (see `data`): the
//! three numbers here, `Taper` there. The method 151 with an R and an L value makes the same
//! hole as the ratio R / L and is not offered.

use se_com::automation::{Handle, Target, Value};

use super::data::shown;
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::hole::taper::TREATMENT_TAPERED;
use crate::backend::modeling::hole::{HoleKind, HoleShape, Taper};

/// The members that hold whole numbers, with what `taper` asks of each, in the order put.
fn numbers(taper: Taper) -> [(&'static str, i64); 3] {
    [
        ("TreatmentType", TREATMENT_TAPERED),
        ("TaperMethod", taper.by.method()),
        ("TaperDimType", taper.diameter_at.constant()),
    ]
}

/// The members to put on the hole data for `taper`, in order: the treatment, the method, the
/// taper, then the end the diameter is at.
fn puts(taper: Taper) -> [(&'static str, Value); 4] {
    let [treatment, method, at] = numbers(taper).map(|(member, value)| (member, Value::Int(value)));
    [treatment, method, ("Taper", Value::Float(taper.by.value())), at]
}

/// Put `taper` on the hole data `data`.
pub(super) fn put_taper<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    taper: Taper,
) -> Result<(), BackendError> {
    for (member, value) in puts(taper) {
        let what = format!("HoleData.{member} (put)");
        reader.act(Act::Put, data.into(), member, &[value], &what)?;
    }
    Ok(())
}

/// What the hole data `data` holds of a tapered hole's treatment, method and diameter end
/// that differs from what `shape` asks, in words; nothing is read for any other kind.
pub(super) fn taper_differences<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    shape: &HoleShape,
) -> Result<Vec<String>, BackendError> {
    let HoleKind::Tapered(taper) = shape.kind else {
        return Ok(Vec::new());
    };
    let t = Target::from(data);
    let mut wrong = Vec::new();
    for (member, asked) in numbers(taper) {
        let read = reader.integer(t, member, &format!("HoleData.{member}"))?;
        if read != Some(asked) {
            wrong.push(format!("{member} is {}, asked {asked}", shown(read)));
        }
    }
    Ok(wrong)
}
