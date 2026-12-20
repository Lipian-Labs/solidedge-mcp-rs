// SPDX-License-Identifier: MIT OR Apache-2.0
//! A sketch on an angled plane: parallel to no base plane, so the base axes the rules tie
//! points and directions to are not known. Measured on Solid Edge 2026 only that a profile can
//! be drawn on such a plane and ends valid; how its 2-D axes lie in the part, and what the
//! other base planes project to there, was not measured. So every relation and dimension that
//! needs the base axes is left out and named as left open, and Solid Edge says whether the
//! sketch is fully defined.

use super::{ConstraintPlan, SketchSpec};

/// Why a relation or dimension to the base axes is left out.
const NO_BASE_AXES: &str = "not added: the plane is angled, and its base axes are not known";

/// Move every relation and dimension of `plan` that needs the base axes to its list of what
/// is left open.
pub(super) fn drop_base(plan: &mut ConstraintPlan, spec: &SketchSpec) {
    let (relations, dropped): (Vec<_>, Vec<_>) =
        std::mem::take(&mut plan.relations).into_iter().partition(|r| !r.needs_base());
    plan.relations = relations;
    for relation in dropped {
        plan.free.push(format!("{} ({NO_BASE_AXES})", relation.label(spec)));
    }
    let (dimensions, dropped): (Vec<_>, Vec<_>) =
        std::mem::take(&mut plan.dimensions).into_iter().partition(|d| !d.needs_base());
    plan.dimensions = dimensions;
    for dimension in dropped {
        plan.free.push(format!("{} ({NO_BASE_AXES})", dimension.label()));
    }
}
