// SPDX-License-Identifier: MIT OR Apache-2.0
//! The base axes of a sketch on an angled plane (issue 108): two construction lines through
//! the sketch's origin, one along its x axis and one along its y axis, each fixed.
//!
//! Measured on Solid Edge 2026: on a profile on an angled plane, `Profile.ProjectRefPlane`
//! answers a null object, with no error, for every base plane and for the parent and pivot, so
//! nothing projects. With the two lines drawn (`Lines2d.AddBy2Points`), made construction
//! elements (`Profile.ToggleConstruction(line)`) and fixed (`Relations2d.AddFix(line)`), the
//! usual distance dimensions to them locate the sketch, and `ProfileSet.IsUnderDefined` reads
//! false.
//!
//! The lines are drawn after the sketch's elements and its axis line, so they take no place
//! the plan's element numbers name, and they are not counted as elements. Their handles are
//! released with the base axes. A step Solid Edge refuses releases what was made and leaves
//! the base axes out of the plan (see `backend/constraints/no_base.rs`). A line made before the
//! refusal stays in the profile: as a construction element, or, when its own toggle was
//! refused, as drawn geometry, which `Profile.End` then judges with the rest (not measured). A
//! lost connection or a timeout fails the sketch as elsewhere.

use se_com::automation::{Handle, Value};

use super::Collections;
use crate::backend::BackendError;
use crate::backend::com::modeling::{call_object, get_object, refusal};
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::constraints::ConstraintPlan;
use crate::backend::modeling::SketchSpec;

/// Half the length of each construction line, in metres: the measured lines ran from -0.05 to
/// 0.05 m along the sketch's x and y axes.
const HALF_LENGTH_M: f64 = 0.05;
/// The ends of the line along the sketch's x axis: x1, y1, x2, y2 in metres.
const X_LINE: [f64; 4] = [-HALF_LENGTH_M, 0.0, HALF_LENGTH_M, 0.0];
/// The ends of the line along the sketch's y axis.
const Y_LINE: [f64; 4] = [0.0, -HALF_LENGTH_M, 0.0, HALF_LENGTH_M];
/// The label of the add of a construction line.
const ADD: &str = "Lines2d.AddBy2Points (construction line)";
/// The label of making a line a construction element.
const TOGGLE: &str = "Profile.ToggleConstruction";
/// The label of fixing a construction line.
const FIX: &str = "Relations2d.AddFix";

/// What a step answered: done, or Solid Edge's refusal in words.
type Step<T> = Result<T, String>;

/// The base x and y axes of the sketch `spec` on an angled plane: the two fixed construction
/// lines drawn in `profile`. When Solid Edge refuses a step, `None`, and `plan` leaves what
/// needs the base axes open.
pub(super) fn construction_axes<A: Automation>(
    reader: &mut Reader<'_, A>,
    (profile, collections): (Handle, &mut Collections),
    (plan, spec): (&mut ConstraintPlan, &SketchSpec),
) -> Result<Option<(Handle, Handle)>, BackendError> {
    match both_lines(reader, (profile, collections))? {
        Ok(axes) => Ok(Some(axes)),
        Err(cause) => {
            plan.leave_base_open(spec, &cause);
            Ok(None)
        }
    }
}

/// The x line, then the y line, both construction elements, then both fixed. On a refusal
/// the lines made are released.
fn both_lines<A: Automation>(
    reader: &mut Reader<'_, A>,
    (profile, collections): (Handle, &mut Collections),
) -> Result<Step<(Handle, Handle)>, BackendError> {
    let x = match construction_line(reader, (profile, collections), X_LINE)? {
        Ok(x) => x,
        Err(cause) => return Ok(Err(cause)),
    };
    let y = match construction_line(reader, (profile, collections), Y_LINE)? {
        Ok(y) => y,
        Err(cause) => {
            reader.release(x);
            return Ok(Err(cause));
        }
    };
    match fix_both(reader, profile, (x, y))? {
        Ok(()) => Ok(Ok((x, y))),
        Err(cause) => {
            reader.release(x);
            reader.release(y);
            Ok(Err(cause))
        }
    }
}

/// One line with the ends `ends`, made a construction element. A line whose toggle is refused
/// is released.
fn construction_line<A: Automation>(
    reader: &mut Reader<'_, A>,
    (profile, collections): (Handle, &mut Collections),
    ends: [f64; 4],
) -> Result<Step<Handle>, BackendError> {
    let lines = match Collections::get(&mut collections.lines, reader, profile, "Lines2d") {
        Ok(lines) => lines,
        Err(e) => return Ok(Err(refusal(e)?)),
    };
    let line = match call_object(reader, lines, "AddBy2Points", &ends.map(Value::Float), ADD) {
        Ok(line) => line,
        Err(e) => return Ok(Err(refusal(e)?)),
    };
    let toggled = call_on(reader, (profile, "ToggleConstruction", TOGGLE), line)?;
    if toggled.is_err() {
        reader.release(line);
    }
    Ok(toggled.map(|()| line))
}

/// Fix both lines with `Relations2d.AddFix`; the relations answered are released.
fn fix_both<A: Automation>(
    reader: &mut Reader<'_, A>,
    profile: Handle,
    (x, y): (Handle, Handle),
) -> Result<Step<()>, BackendError> {
    let relations = match get_object(reader, profile, "Relations2d", "Profile.Relations2d") {
        Ok(relations) => relations,
        Err(e) => return Ok(Err(refusal(e)?)),
    };
    let mut fixed = Ok(());
    for line in [x, y] {
        fixed = call_on(reader, (relations, "AddFix", FIX), line)?;
        if fixed.is_err() {
            break;
        }
    }
    reader.release(relations);
    Ok(fixed)
}

/// Call `member` (labelled `what`) on `target` with `line`; an object answered is released.
fn call_on<A: Automation>(
    reader: &mut Reader<'_, A>,
    (target, member, what): (Handle, &str, &str),
    line: Handle,
) -> Result<Step<()>, BackendError> {
    match reader.act(Act::Call, target.into(), member, &[Value::Object(line)], what) {
        Ok(answer) => {
            if let Value::Object(h) = answer {
                reader.release(h);
            }
            Ok(Ok(()))
        }
        Err(e) => Ok(Err(refusal(e)?)),
    }
}
