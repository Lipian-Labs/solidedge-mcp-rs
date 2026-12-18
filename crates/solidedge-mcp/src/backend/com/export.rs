// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of `se_export`, on the session registry (see `backend::export` for the formats,
//! the silent native copy and the dialogs it avoids).
//!
//! # Members used
//!
//! All checked in the API index built from the installed type libraries. Document: `Name`,
//! `FullName`, `Path`, `Dirty` (gets) and `SaveCopyAs(newname)` (method; only the first
//! argument is sent). `DisplayAlerts` is never put.
//!
//! The document's full path and `Dirty` are read before the call and again after it, and the
//! file is checked (`backend::export::file_check`); the export never changes the document, so
//! either changing is reported. A file that fails its check is left on disk.

use std::path::Path;

use se_com::automation::Value;

use super::lifecycle::{Identified, identify, with_note};
use super::modeling::Registry;
use super::{Act, Automation, BackendError, Reader};
use crate::backend::export::{DocState, ExportFormat, ExportSpec, Exported, check_file};
use crate::backend::lifecycle::{Outcome, still_free_for_export};

/// What a timed-out `SaveCopyAs` may still do.
const EXPORT_MAY_FINISH: &str = "Solid Edge may still write the file; look at it before \
                                 calling again, since an existing file is never overwritten";
/// What a timed-out IGES export adds.
const SLOW_EXPORT: &str = "IGES takes about 7 s, so raise SE_MCP_TIMEOUT_MS for it";
/// What an error after `SaveCopyAs` returned says.
const WRITTEN_ALREADY: &str = "the copy was written; look at the file";

/// `se_export`: see [`Backend::document_export`](crate::backend::Backend::document_export).
pub(super) fn export<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &ExportSpec,
) -> Result<Outcome<Exported>, BackendError> {
    let Identified { handle: doc, full, .. } = identify(reader, registry, spec.document)?;
    let dirty = reader.boolean(doc.into(), "Dirty", "Document.Dirty")?;
    let before = DocState { full_path: full, dirty };
    if let Err(refusal) = still_free_for_export(&spec.path) {
        return Ok(Err(refusal));
    }
    let args = [Value::Str(spec.path.clone())];
    reader
        .act(Act::Call, doc.into(), "SaveCopyAs", &args, "Document.SaveCopyAs")
        .map_err(|e| timeout_note(e, spec.format))?;
    let (_, full_path) =
        reader.identity(doc, "Document").map_err(|e| with_note(e, WRITTEN_ALREADY))?;
    let dirty = reader
        .boolean(doc.into(), "Dirty", "Document.Dirty")
        .map_err(|e| with_note(e, WRITTEN_ALREADY))?;
    let after = DocState { full_path, dirty };
    let file = check_file(Path::new(&spec.path), spec.format);
    let (document, format, path) = (spec.document, spec.format, spec.path.clone());
    Ok(Ok(Exported { document, format, path, before, after, file }))
}

/// A timeout of `SaveCopyAs` with what Solid Edge may still do, and for a slow format (IGES)
/// what to raise; any other error as it is.
fn timeout_note(error: BackendError, format: ExportFormat) -> BackendError {
    if !matches!(error, BackendError::Timeout { .. }) {
        return error;
    }
    if format.is_slow() {
        with_note(error, &format!("{EXPORT_MAY_FINISH}; {SLOW_EXPORT}"))
    } else {
        with_note(error, EXPORT_MAY_FINISH)
    }
}

#[cfg(test)]
mod tests;
