// SPDX-License-Identifier: MIT OR Apache-2.0
//! A sketch on an angled plane whose construction lines could not be made. The tool records no
//! base plane for an angled plane, so its base axes are two fixed construction lines the
//! backend draws through the sketch's origin; when Solid Edge refuses one of those steps there
//! are no base axes, every relation and dimension that needs them is left out and named as
//! left open, and Solid Edge says whether the sketch is fully defined.

use super::{ConstraintPlan, SketchSpec};

/// Why a relation or dimension to the base axes is left out.
const NO_CONSTRUCTION_LINES: &str =
    "not added: the construction lines along the sketch's axes could not be made";

impl ConstraintPlan {
    /// Move every relation and dimension that needs the base axes to the list of what is left
    /// open, after a line naming `cause`, Solid Edge's answer to the construction lines.
    pub fn leave_base_open(&mut self, spec: &SketchSpec, cause: &str) {
        self.free.push(format!("construction lines along the sketch's x and y axes: {cause}"));
        let (relations, dropped): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.relations).into_iter().partition(|r| !r.needs_base());
        self.relations = relations;
        for relation in dropped {
            self.free.push(format!("{} ({NO_CONSTRUCTION_LINES})", relation.label(spec)));
        }
        let (dimensions, dropped): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.dimensions).into_iter().partition(|d| !d.needs_base());
        self.dimensions = dimensions;
        for dimension in dropped {
            self.free.push(format!("{} ({NO_CONSTRUCTION_LINES})", dimension.label()));
        }
    }
}
