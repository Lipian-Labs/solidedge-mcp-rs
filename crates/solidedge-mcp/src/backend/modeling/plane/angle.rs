// SPDX-License-Identifier: MIT OR Apache-2.0
//! The checks of an angled reference plane that need no Solid Edge: its angle and its pivot.
//!
//! Measured on Solid Edge 2026, in an ordered part. `RefPlanes.AddAngularByAngle(parent,
//! angle, side, pivot, pivot origin, local)` answers a `RefPlane` that turns about the line
//! where the parent meets the pivot plane. The angle is in radians; the side is the
//! [`NORMAL_SIDE`](super::NORMAL_SIDE) or [`REVERSE_NORMAL_SIDE`](super::REVERSE_NORMAL_SIDE)
//! of the parallel add. With parent base plane 1 (normal 0, 0, 1) and pivot base plane 2
//! (normal 1, 0, 0), 30 degrees on the normal side gives the normal (0.5, 0, 0.866), on the
//! other side (-0.5, 0, 0.866); a negative angle on the normal side gives the same plane as
//! the positive one on the other side. So one signed angle is enough: its size is sent, and
//! its sign picks the side, as the offset's does. With pivot base plane 3 (normal 0, -1, 0),
//! 30 degrees on the normal side gives (0, -0.5, 0.866): the normal turns from the parent's
//! towards the pivot's.
//!
//! 90 degrees gives a plane where the pivot plane lies, 200 degrees is taken as given, and 0
//! degrees gives a plane on the parent; none raises an error. The parent as its own pivot
//! raises nothing either: the plane is made on the parent with a status that is not OK. So an
//! angle of 0 or 180 degrees and a pivot that is the parent are refused here, and so is a
//! pivot known to be parallel to the parent (both parallel to the same base plane), which
//! meets it in no line; that case was not measured. A made parallel plane works as the pivot.

use super::PlaneSite;

/// An angle is less than this many degrees either way.
pub const MAX_ANGLE_DEG: f64 = 360.0;
/// Half a turn, in degrees: a plane at this angle to its parent, or at none, lies on it.
pub const HALF_TURN_DEG: f64 = 180.0;
/// Two angles closer than this many degrees count as one.
pub const ANGLE_TOLERANCE_DEG: f64 = 1e-6;

/// What `angle` takes, for the refusals.
const ANGLE_FORMS: &str = "give an angle in degrees, more than -360 and less than 360, that is \
    not 0 or 180: positive turns the plane's normal from the normal of `from` towards the \
    normal of `pivot`, negative the other way";

/// Whether `degrees` is within [`ANGLE_TOLERANCE_DEG`] of a whole number of half turns.
fn on_parent(degrees: f64) -> bool {
    let size = degrees.abs();
    let turns = [0.0, HALF_TURN_DEG, MAX_ANGLE_DEG];
    turns.iter().any(|turn| (size - turn).abs() <= ANGLE_TOLERANCE_DEG)
}

/// An angle of an angled plane: a number, more than -[`MAX_ANGLE_DEG`] and less than
/// [`MAX_ANGLE_DEG`], and not 0 or 180 degrees, at which the plane would lie on its parent.
///
/// # Errors
///
/// A sentence that says what to give instead.
pub fn check_angle(degrees: f64) -> Result<(), String> {
    if !degrees.is_finite() || degrees.abs() >= MAX_ANGLE_DEG {
        return Err(format!("`angle` is {degrees} degrees; {ANGLE_FORMS}."));
    }
    if on_parent(degrees) {
        return Err(format!(
            "`angle` is {degrees} degrees; at 0 or 180 degrees the plane would lie on `from`. \
             Give another angle, or `offset` with `units` instead of `angle` and `pivot` for a \
             plane parallel to `from`."
        ));
    }
    Ok(())
}

/// The pivot of a plane at an angle to `site`: another plane, not known to be parallel to
/// `site`.
///
/// # Errors
///
/// A sentence for a pivot that is `site` itself, or that is parallel to the same base plane.
pub fn check_pivot(site: PlaneSite, pivot: PlaneSite) -> Result<(), String> {
    let named = pivot.parent;
    if named == site.parent {
        return Err(format!(
            "`pivot` is {named}, the same plane as `from`; give a plane that crosses `from`: the \
             new plane turns about the line where the two meet."
        ));
    }
    match (site.base, pivot.base) {
        (Some(a), Some(b)) if a == b => Err(format!(
            "`pivot` is {named}, which is parallel to `from` (both are parallel to reference \
             plane {a}), so the two meet in no line to turn about; give a plane that crosses \
             `from`."
        )),
        _ => Ok(()),
    }
}
