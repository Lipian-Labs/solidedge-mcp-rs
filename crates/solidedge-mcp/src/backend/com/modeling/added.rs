// SPDX-License-Identifier: MIT OR Apache-2.0
//! What an error says about the feature its call was adding (issue 64). A feature tool changes
//! the model with one add call and then frames the window and re-reads. An error before the
//! add call, or a definite refusal of it, means nothing changed, and stays as it is. A timeout
//! of the add call, or any error after it, gets a note in plain words, since a caller who
//! simply calls again would add a second feature. The error's kind never changes.

use crate::backend::BackendError;
use crate::backend::modeling::{FEATURE_ADDED, FEATURE_MAY_BE_ADDED};

/// The answer of the call that adds a feature. A timeout gets the note that the feature may
/// be there: Solid Edge may still finish the call. A refusal is definite and gets none. A
/// lost connection gets none either: the registry is cleared then, so the call cannot be
/// repeated with the same ids.
pub(super) fn sent<T>(answer: Result<T, BackendError>) -> Result<T, BackendError> {
    match answer {
        Err(error @ BackendError::Timeout { .. }) => Err(noted(error, FEATURE_MAY_BE_ADDED)),
        other => other,
    }
}

/// `error` of a step after the add, with the note that the feature was added.
pub(super) fn after_add(error: BackendError) -> BackendError {
    noted(error, FEATURE_ADDED)
}

/// `error` with `note` in brackets after its own text; the kind stays. Also used for the
/// notes of a failed sketch and of a new part (issue 60).
pub(super) fn noted(error: BackendError, note: &str) -> BackendError {
    let with = |text: String| format!("{text} ({note})");
    match error {
        BackendError::NotRunning { detail } => BackendError::NotRunning { detail: with(detail) },
        BackendError::Busy { detail } => BackendError::Busy { detail: with(detail) },
        BackendError::Timeout { what, waited } => {
            BackendError::Timeout { what: with(what), waited }
        }
        BackendError::Disconnected { detail } => {
            BackendError::Disconnected { detail: with(detail) }
        }
        BackendError::NotFound { what } => BackendError::NotFound { what: with(what) },
        BackendError::Unsupported { what } => BackendError::Unsupported { what: with(what) },
        BackendError::Failed { cause } => BackendError::Failed { cause: with(cause) },
    }
}
