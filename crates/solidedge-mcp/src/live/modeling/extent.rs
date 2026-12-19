// SPDX-License-Identifier: MIT OR Apache-2.0
//! The extent of `se_extrude` and `se_cut_extrude`: the choice between `distance`,
//! `through_all` and `through_next`, the dry-run text of an extrusion and the line that names
//! the extent read back from the made feature.

use super::{UnitsArg, dry_run_text};
use crate::backend::modeling::{Extent, ExtrudeSpec, FeatureDone, extent_type_words, length};

/// The refusal of more than one extent.
const SEVERAL: &str = "Give only one of `distance`, `through_all: true` and `through_next: true`.";
/// The refusal of a `distance` without its unit.
const NO_UNITS: &str = "`units` is needed with `distance`: \"in\" or \"mm\".";
/// What a dry run of a through-all or through-next protrusion cannot check.
const NEEDS_BODY_AHEAD: &str = "The part must already have a body, with material ahead of the \
    profile on that side; a dry run cannot check either.";
/// What a dry run of a through-all or through-next cut cannot check.
pub(in crate::live) const NEEDS_MATERIAL_AHEAD: &str = "Material must lie ahead of the profile \
    on that side; a dry run cannot check that.";

/// The extent arguments of an extrusion tool.
#[derive(Debug, Clone, Copy)]
pub(in crate::live) struct ExtentArgs {
    /// `distance`.
    pub(in crate::live) distance: Option<f64>,
    /// `units`.
    pub(in crate::live) units: Option<UnitsArg>,
    /// `through_all`.
    pub(in crate::live) through_all: Option<bool>,
    /// `through_next`.
    pub(in crate::live) through_next: Option<bool>,
}

/// The one extent `args` gives: a `distance` with `units`, `through_all: true` or
/// `through_next: true`. `size` names the distance in words, e.g. `cut depth`.
///
/// # Errors
///
/// The text of an error result: no extent, more than one, a distance without units or out of
/// range.
pub(in crate::live) fn chosen_extent(args: &ExtentArgs, size: &str) -> Result<Extent, String> {
    let (all, next) = (args.through_all == Some(true), args.through_next == Some(true));
    match (args.distance, all, next) {
        (None, false, false) => Err(format!(
            "Give the {size} as `distance` with `units`, or `through_all: true`, or \
             `through_next: true`."
        )),
        (Some(distance), false, false) => {
            let Some(units) = args.units else {
                return Err(NO_UNITS.to_owned());
            };
            Ok(Extent::Finite(length(distance, units.units(), "distance")?))
        }
        (None, true, false) => Ok(Extent::ThroughAll),
        (None, false, true) => Ok(Extent::ThroughNext),
        _ => Err(SEVERAL.to_owned()),
    }
}

/// The text of an extruded protrusion's dry run.
#[must_use]
pub fn extrude_dry_run(spec: &ExtrudeSpec) -> String {
    let (extent, note) = match spec.extent {
        Extent::Finite(metres) => (format!("{metres} m"), String::new()),
        Extent::ThroughAll | Extent::ThroughNext => {
            let words = spec.extent.words().unwrap_or_default();
            (words.to_owned(), format!(" {NEEDS_BODY_AHEAD}"))
        }
    };
    dry_run_text(&format!(
        "{} would be extruded {extent} to the {} side in {}.{note}",
        spec.sketch,
        spec.side.label(),
        spec.document
    ))
}

/// The line that names the extent read back from a through-all or through-next feature;
/// nothing for a feature whose `ExtentType` was not read.
pub(super) fn extent_line(done: &FeatureDone) -> String {
    done.extent_type
        .map(|raw| format!("Extent: {} (ExtentType {raw} read back).\n", extent_type_words(raw)))
        .unwrap_or_default()
}
