// SPDX-License-Identifier: MIT OR Apache-2.0
//! The errors of `se_hole` after something changed: a hole deleted again because it removed
//! nothing or because its thread could not be modelled, and the holes of the call that were
//! added before and stay.

use super::Undone;
use crate::backend::BackendError;
use crate::backend::modeling::hole::thread::MAX_THREAD_TEXT;
use crate::backend::modeling::hole::{HoleExtent, HoleKind, HoleMade, HoleSpec, in_units};
use crate::backend::modeling::{DocId, Point};
use crate::live::safe_text;

/// The holes of this call that were added and stay, as a sentence without its full stop.
fn added_text(added: &[HoleMade]) -> String {
    if added.is_empty() {
        return "No hole of this call was added".to_owned();
    }
    let name = |h: &HoleMade| h.name.clone().unwrap_or_else(|| "(no name)".to_owned());
    let names: Vec<String> = added.iter().map(name).collect();
    format!(
        "The first {} centre(s) of this call got their holes, which stay: {}",
        added.len(),
        names.join(", ")
    )
}

/// Adds to a failed call the holes that were added before it and stay.
pub(super) fn noting_added(error: BackendError, added: &[HoleMade]) -> BackendError {
    match error {
        BackendError::Failed { cause } => {
            BackendError::Failed { cause: format!("{cause}. {}", added_text(added)) }
        }
        other => other,
    }
}

/// The error for a hole that was deleted again, from the centre's position (0-based), why it
/// was deleted and what could not be deleted.
pub(super) fn undone(
    spec: &HoleSpec,
    (index, why, kept): (usize, Undone, Option<String>),
    added: &[HoleMade],
) -> BackendError {
    let centre = spec.centres.get(index).copied().unwrap_or(Point { x: 0.0, y: 0.0 });
    let place = format!(
        "centre {} of {} ({}, {})",
        index.saturating_add(1),
        spec.centres.len(),
        in_units(centre.x, spec.units),
        in_units(centre.y, spec.units)
    );
    let cleaned = kept.map_or_else(
        || "so the feature and its profile were deleted again".to_owned(),
        |kept| format!("and deleting it did not fully work: {kept}"),
    );
    let cause = match why {
        Undone::RemovedNothing => removed_nothing(spec, &place, &cleaned),
        Undone::NotModelled => not_modelled(spec, &place, &cleaned),
    };
    BackendError::Failed { cause: format!("{cause} {}", added_text(added)) }
}

/// Why a hole Solid Edge added with a failed status was deleted, up to the holes that stay.
fn removed_nothing(spec: &HoleSpec, place: &str, cleaned: &str) -> String {
    let causes = match spec.shape.extent {
        HoleExtent::FromTo { from, to } => format!(
            "the centre is off the part, there is no material between {from} and {to} there \
             (the planes lie outside the body), or its sizes do not fit the material there"
        ),
        HoleExtent::Finite { .. } | HoleExtent::ThroughAll | HoleExtent::ThroughNext => format!(
            "the centre is off the part, the hole points away from the material (it went to the \
             {} side; try the other `side`), or its sizes do not fit the material there (a \
             counterbore or countersink too wide or too deep)",
            spec.side.label()
        ),
    };
    format!(
        "the hole at {place} removed no material: Solid Edge added it with a failed status and \
         no error, {cleaned}. Likely causes: {causes}."
    )
}

/// Why a hole whose thread was asked to be modelled and was not was deleted, up to the holes
/// that stay.
fn not_modelled(spec: &HoleSpec, place: &str, cleaned: &str) -> String {
    let thread = match &spec.shape.kind {
        HoleKind::Tapped(thread) => format!(
            "the thread of size \"{}\" from the hole database \"{}\"",
            safe_text(&thread.size, MAX_THREAD_TEXT),
            safe_text(&thread.standard, MAX_THREAD_TEXT)
        ),
        HoleKind::Simple
        | HoleKind::Counterbore { .. }
        | HoleKind::Countersink { .. }
        | HoleKind::Counterdrill { .. }
        | HoleKind::Tapered(_) => "the thread".to_owned(),
    };
    format!(
        "{thread} of the hole at {place} could not be modelled: Solid Edge made the hole with a \
         cosmetic thread and no error (`CreatePhysicalThread` did not read true), {cleaned}. \
         The likely cause: that size has no pitch in the hole database, which Solid Edge reads \
         when it starts (after adding one, restart Solid Edge). Without `physical_thread` the \
         hole gets a cosmetic thread."
    )
}

/// The error for a part without a body.
pub(super) fn no_body(document: DocId) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "a body in {document} to put a hole in (it has no solid yet; make one with \
             se_extrude or se_revolve first)"
        ),
    }
}
