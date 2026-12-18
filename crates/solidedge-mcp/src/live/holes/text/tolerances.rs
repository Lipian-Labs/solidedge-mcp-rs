// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words of `se_hole` for the tolerances on a hole's sizes: one clause per tolerance, in
//! the units of the call, and that a tolerance changes nothing in the solid (measured on Solid
//! Edge 2026: a hole removes the same with one as without).
//!
//! A fit class's limits come from Solid Edge: the answer gives them as the first hole's data
//! read them back, and a dry run, which sends nothing, says they are read when the hole is
//! made.

use crate::backend::modeling::Units;
use crate::backend::modeling::hole::{Fit, FitRead, HoleMade, HoleSpec, Tolerance};

/// What a tolerance means for the solid.
const STORED: &str = "A tolerance is stored on the hole and does not change the solid.";
/// What a dry run says in place of a fit class's limits.
const LIMITS_LATER: &str = "its limits are read when the hole is made";
/// What the answer says when Solid Edge did not answer a fit class's limits.
const LIMITS_UNREAD: &str = "its limits were not answered";

/// A fit class's limits in words: as `made` read them back, or, before any hole is made, that
/// they are read then.
fn limit_words(made: Option<&HoleMade>, units: Units) -> String {
    let Some(made) = made else {
        return LIMITS_LATER.to_owned();
    };
    match made.fit.and_then(FitRead::limits) {
        Some(limits) => format!("{}, read back", limits.words(units)),
        None => LIMITS_UNREAD.to_owned(),
    }
}

/// A fit in words, e.g. `H7 with shaft g6 (+0.0127 / 0 mm, read back)`.
fn fit_words(fit: Fit, made: Option<&HoleMade>, units: Units) -> String {
    let shaft = fit.shaft.map(|shaft| format!(" with shaft {shaft}")).unwrap_or_default();
    format!("{}{shaft} ({})", fit.hole, limit_words(made, units))
}

/// The tolerances of `spec` as one line without its line break: a clause per tolerance, e.g.
/// `diameter +0.1 / -0.05 mm`, then that a tolerance does not change the solid. `made` is the
/// first hole of the answer, `None` in a dry run. `None` for a hole without tolerances.
pub(super) fn tolerance_words(spec: &HoleSpec, made: Option<&HoleMade>) -> Option<String> {
    let units = spec.units;
    let clause = |tolerance: Tolerance| match tolerance {
        Tolerance::Unit(deviations) => deviations.words(units),
        Tolerance::Fit(fit) => fit_words(fit, made, units),
    };
    let clauses: Vec<String> = spec
        .options
        .tolerances
        .given()
        .map(|(of, tolerance)| format!("{} {}", of.words(), clause(tolerance)))
        .collect();
    if clauses.is_empty() {
        return None;
    }
    Some(format!("Tolerances: {}. {STORED}", clauses.join("; ")))
}
