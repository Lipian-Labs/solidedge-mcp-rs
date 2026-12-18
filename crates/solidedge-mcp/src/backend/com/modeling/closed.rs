// SPDX-License-Identifier: MIT OR Apache-2.0
//! Registered documents the user closed in Solid Edge (issue 60). A registry entry otherwise
//! goes only with `se_close` or a lost connection, so the caps on documents and sketches would
//! count documents closed by hand.
//!
//! A closed document is told by one cheap read of its `Name`: the object behind a handle whose
//! document was closed answers as gone (`ObjectGone`), which the reader reports as not found
//! (as `lifecycle` found for `se_save` and `se_close`). A document that is busy or does not
//! answer in time is kept. The check runs only when a cap would refuse, so a call under the caps
//! sends nothing more, and after a call failed on an object that went away.

use super::registry::Registry;
use crate::backend::BackendError;
use crate::backend::com::{Automation, OBJECT_WENT_AWAY, Reader};
use crate::backend::modeling::DocId;

/// Take document `id` and its sketches out of the registry and release their handles.
pub(in crate::backend::com) fn drop_doc<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    id: DocId,
) {
    for handle in registry.remove_doc(id) {
        reader.release(handle);
    }
}

/// The error for registered documents found closed in Solid Edge, now dropped.
pub(in crate::backend::com) fn gone(ids: &[DocId]) -> BackendError {
    let names: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let what = match names.as_slice() {
        [one] => format!("document {one}: it was closed in Solid Edge and is no longer registered"),
        many => format!(
            "documents {}: they were closed in Solid Edge and are no longer registered",
            many.join(", ")
        ),
    };
    BackendError::NotFound { what }
}

/// Drop every registered document that was closed in Solid Edge, with its sketches; the ids
/// dropped. The first document that is busy or does not answer in time ends the check: it and
/// the ones after it are kept. A lost connection is an error.
pub(super) fn drop_closed<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
) -> Result<Vec<DocId>, BackendError> {
    let mut dropped = Vec::new();
    for entry in registry.entries() {
        match reader.string(entry.handle.into(), "Name", "Document.Name") {
            Ok(_) => {}
            Err(BackendError::NotFound { .. }) => {
                drop_doc(reader, registry, entry.id);
                dropped.push(entry.id);
            }
            Err(e @ BackendError::Disconnected { .. }) => return Err(e),
            Err(_) => break,
        }
    }
    Ok(dropped)
}

/// Whether a cap leaves room: when `full` says the registry is full, the documents closed in
/// Solid Edge are dropped first and `full` is asked again.
pub(super) fn has_room<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    full: impl Fn(&Registry) -> bool,
) -> Result<bool, BackendError> {
    if full(registry) {
        drop_closed(reader, registry)?;
    }
    Ok(!full(registry))
}

/// After a call failed on an object that went away: the registered documents closed in Solid
/// Edge are dropped and the error names them. When none was closed the error stays as it is;
/// a connection lost during the check is the error then.
pub(super) fn after_gone<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    error: BackendError,
) -> BackendError {
    match drop_closed(reader, registry) {
        Ok(dropped) if dropped.is_empty() => error,
        Ok(dropped) => gone(&dropped),
        Err(lost) => lost,
    }
}

/// Whether `error` says that the object behind a handle went away (see `fatal` in `com`).
pub(super) fn went_away(error: &BackendError) -> bool {
    matches!(error, BackendError::NotFound { what } if what.contains(OBJECT_WENT_AWAY))
}
