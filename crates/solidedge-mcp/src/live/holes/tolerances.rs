// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `tolerances` argument of `se_hole`, and its conversion to the backend's tolerances in
//! metres. Each key is one size of the hole; its value holds either two signed deviations
//! (`upper` and `lower`) or, for the hole's diameter only, a fit class (`fit`, with an optional
//! `shaft` class). Every key is read into the same plain struct of optional fields, so that a
//! wrong mix is refused here in the tool's own words. Which hole takes which tolerance, and the
//! deviations themselves, are checked with the hole's other sizes, by the backend's plain data.

use schemars::JsonSchema;
use serde::Deserialize;

use crate::backend::modeling::Units;
use crate::backend::modeling::hole::{
    ClassName, Deviations, Fit, Tolerance, ToleranceOf, Tolerances,
};

/// Why an empty `tolerances` is refused.
const EMPTY: &str = "`tolerances` is empty; give at least one of `diameter`, `depth`, \
    `counterbore_diameter`, `counterbore_depth` and `countersink_diameter`, or leave it out.";

/// A tolerance on one size of a hole: `upper` and `lower`, or (for `diameter` only) `fit`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, JsonSchema)]
pub struct ToleranceArg {
    /// The upper deviation from the size, signed, in the call's `units`, e.g. 0.1. Give it
    /// together with `lower`.
    pub upper: Option<f64>,
    /// The lower deviation from the size, signed, in the call's `units`, e.g. -0.05; not above
    /// `upper`. Give 0 for a side without a deviation.
    pub lower: Option<f64>,
    /// For `diameter` only, in place of `upper` and `lower`: the hole's fit class, e.g. "H7".
    /// Solid Edge gives its limits; a class it does not know for the diameter is refused.
    #[schemars(length(min = 1, max = 16))]
    pub fit: Option<String>,
    /// With `fit`: the fit class of the shaft that goes into the hole, e.g. "g6". It is stored
    /// and changes nothing in the limits.
    #[schemars(length(min = 1, max = 16))]
    pub shaft: Option<String>,
}

/// The tolerances of a hole's sizes. Each is stored on the hole and changes nothing in the
/// solid.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, JsonSchema)]
pub struct TolerancesArg {
    /// On the hole's diameter: {"upper": 0.1, "lower": -0.05} or {"fit": "H7"} (with an
    /// optional "shaft": "g6"). Not for a tapped or a tapered hole.
    pub diameter: Option<ToleranceArg>,
    /// On the hole's `depth`: {"upper": ..., "lower": ...}. Only for a hole with a `depth`.
    pub depth: Option<ToleranceArg>,
    /// On `counterbore_diameter`: {"upper": ..., "lower": ...}. For a counterbore or a
    /// counterdrill.
    pub counterbore_diameter: Option<ToleranceArg>,
    /// On `counterbore_depth`: {"upper": ..., "lower": ...}. For a counterbore or a
    /// counterdrill.
    pub counterbore_depth: Option<ToleranceArg>,
    /// On `countersink_diameter`: {"upper": ..., "lower": ...}. For a countersink.
    pub countersink_diameter: Option<ToleranceArg>,
}

/// The two deviations of `arg` in metres; both are needed. `key` is for the error text.
fn deviations(arg: &ToleranceArg, key: &str, units: Units) -> Result<Deviations, String> {
    let (Some(upper), Some(lower)) = (arg.upper, arg.lower) else {
        return Err(format!(
            "`tolerances.{key}` needs both `upper` and `lower` (signed deviations in `units`; \
             give 0 for a side without one)."
        ));
    };
    let metres = units.metres();
    Ok(Deviations { upper: upper * metres, lower: lower * metres })
}

/// The fit of `arg`: a hole class, and a shaft class when given. `key` is for the error text.
fn fit(arg: &ToleranceArg, key: &str) -> Result<Fit, String> {
    let Some(hole) = arg.fit.as_deref() else {
        return Err(format!(
            "`tolerances.{key}.shaft` given without `fit`; give the hole's fit class as `fit` \
             too (e.g. \"H7\"), or leave `shaft` out."
        ));
    };
    let hole = ClassName::parse(hole, &format!("tolerances.{key}.fit"))?;
    let shaft = arg.shaft.as_deref();
    let shaft = shaft.map(|shaft| ClassName::parse(shaft, &format!("tolerances.{key}.shaft")));
    Ok(Fit { hole, shaft: shaft.transpose()? })
}

/// The tolerance `arg` asks for on the size `of`: two deviations or a fit, never both and
/// never neither.
fn tolerance(arg: &ToleranceArg, of: ToleranceOf, units: Units) -> Result<Tolerance, String> {
    let key = of.key();
    let has_deviations = arg.upper.is_some() || arg.lower.is_some();
    let has_fit = arg.fit.is_some() || arg.shaft.is_some();
    match (has_deviations, has_fit) {
        (true, true) => Err(format!(
            "`tolerances.{key}` has `upper` or `lower` together with `fit` or `shaft`; give \
             either two deviations (`upper` and `lower`) or a fit class (`fit`), not both."
        )),
        (false, false) => Err(format!(
            "`tolerances.{key}` is empty; give `upper` and `lower` (signed deviations in \
             `units`){}, or leave it out.",
            if of == ToleranceOf::Diameter { " or a `fit` class" } else { "" }
        )),
        (true, false) => deviations(arg, key, units).map(Tolerance::Unit),
        (false, true) => fit(arg, key).map(Tolerance::Fit),
    }
}

/// Why a fit class on the size `of` is refused: it is for the hole's diameter only.
fn fit_elsewhere(of: ToleranceOf) -> String {
    format!(
        "`tolerances.{}` has a `fit` or `shaft`; a fit class is for the hole's diameter only \
         (`tolerances.diameter`). Give `upper` and `lower` here.",
        of.key()
    )
}

/// The deviations `arg` asks for on the size `of`, which takes no fit class.
fn deviations_only(
    arg: Option<&ToleranceArg>,
    of: ToleranceOf,
    units: Units,
) -> Result<Option<Deviations>, String> {
    let Some(arg) = arg else {
        return Ok(None);
    };
    if arg.fit.is_some() || arg.shaft.is_some() {
        return Err(fit_elsewhere(of));
    }
    match tolerance(arg, of, units)? {
        Tolerance::Unit(deviations) => Ok(Some(deviations)),
        Tolerance::Fit(_) => Err(fit_elsewhere(of)),
    }
}

/// The tolerances `arg` asks for, with deviations in metres; none when it is left out. An
/// object without any key is refused.
pub(super) fn hole_tolerances(
    arg: Option<&TolerancesArg>,
    units: Units,
) -> Result<Tolerances, String> {
    let Some(arg) = arg else {
        return Ok(Tolerances::default());
    };
    let diameter = arg.diameter.as_ref();
    let diameter = diameter.map(|arg| tolerance(arg, ToleranceOf::Diameter, units)).transpose()?;
    let only = |arg: &Option<ToleranceArg>, of| deviations_only(arg.as_ref(), of, units);
    let tolerances = Tolerances {
        diameter,
        depth: only(&arg.depth, ToleranceOf::Depth)?,
        counterbore_diameter: only(&arg.counterbore_diameter, ToleranceOf::CounterboreDiameter)?,
        counterbore_depth: only(&arg.counterbore_depth, ToleranceOf::CounterboreDepth)?,
        countersink_diameter: only(&arg.countersink_diameter, ToleranceOf::CountersinkDiameter)?,
    };
    if tolerances.is_empty() {
        return Err(EMPTY.to_owned());
    }
    Ok(tolerances)
}
