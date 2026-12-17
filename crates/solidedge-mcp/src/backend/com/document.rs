// SPDX-License-Identifier: MIT OR Apache-2.0
//! Resolving a [`DocumentRef`] to one checked document object, for every reader of one
//! document's contents.
//!
//! The check and the read are bound to one object: [`checked_document`] reads the identity
//! from the very object it returns, and the caller reads the contents from that handle, so a
//! document closed, replaced or joined by a namesake between the tool's list and this call is
//! refused, never read in its place.
//!
//! # Members used
//!
//! All read-only gets: Application `ActiveDocument`, `Documents`; Documents `Count`,
//! `Item(index)` ([`Reader::item`]'s get-then-call, 1-based); Document `Name`, `FullName`,
//! `Path`, `Type`.

use se_com::automation::{Handle, Target};

use super::{Automation, Object, Reader};
use crate::backend::{BackendError, DocumentHeader, DocumentKind, DocumentRef};
use crate::live::same_file_name;

/// A document found for a call: its handle (recorded by the reader, released by the caller or
/// at the latest with the reader) and what it is.
pub(super) struct CheckedDocument {
    /// The object every later read of this call goes through.
    pub(super) handle: Handle,
    /// Its name and kind, read from that object.
    pub(super) header: DocumentHeader,
}

/// The error for a document that is no longer the one the list showed at `index`.
fn changed(index: usize) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "the document listed at position {} (the documents changed while reading; call \
             again)",
            index.saturating_add(1)
        ),
    }
}

/// Whether the identity read from a document object (`full`: `Some("")` for a document never
/// saved) is the one a list showed.
fn same_document(
    listed_name: Option<&str>,
    listed_full: Option<&str>,
    name: Option<&str>,
    full: Option<&str>,
) -> bool {
    match (listed_full, full) {
        // Never saved: by name, and it must still be unsaved.
        (Some(""), Some("")) => {
            matches!((listed_name, name), (Some(a), Some(b)) if same_file_name(a, b))
        }
        (Some(""), _) | (_, Some("")) => false,
        (Some(a), Some(b)) => same_file_name(a, b),
        // A path that was not read cannot prove anything.
        _ => false,
    }
}

/// The document `target` names as a checked object: the active one (`None` when none is), or
/// the one at the listed position, provided it still has the listed full path (or, never
/// saved, the listed name).
///
/// # Errors
///
/// [`BackendError::NotFound`] when the document at the position is gone or is another one;
/// [`BackendError::Unsupported`] when Solid Edge does not say which document is active; any
/// error of the reads. Every handle obtained on the way is released, also on error.
pub(super) fn checked_document<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
) -> Result<Option<CheckedDocument>, BackendError> {
    let documents = reader.documents()?;
    let count = reader.count(documents)?;
    let (index, listed_name, listed_full) = match target {
        DocumentRef::Active => {
            reader.release(documents);
            if count == Some(0) {
                return Ok(None);
            }
            return match reader.object(
                Target::Root,
                "ActiveDocument",
                "Application.ActiveDocument",
            )? {
                Object::Nothing => Ok(None),
                Object::Unknown => {
                    Err(BackendError::Unsupported { what: "the active document".to_owned() })
                }
                Object::Some(handle) => {
                    let name = reader.string(handle.into(), "Name", "Document.Name")?;
                    let header = DocumentHeader { name, kind: kind(reader, handle)? };
                    Ok(Some(CheckedDocument { handle, header }))
                }
            };
        }
        DocumentRef::At { index, name, full_path } => (*index, name, full_path),
    };
    if count.is_some_and(|n| index >= n) {
        reader.release(documents);
        return Err(changed(index));
    }
    let doc = reader.item(documents, index.saturating_add(1))?;
    reader.release(documents);
    let Some(handle) = doc else { return Err(changed(index)) };
    let (name, full) = reader.identity(handle, "Document")?;
    if !same_document(
        listed_name.as_deref(),
        listed_full.as_deref(),
        name.as_deref(),
        full.as_deref(),
    ) {
        reader.release(handle);
        return Err(changed(index));
    }
    let header = DocumentHeader { name, kind: kind(reader, handle)? };
    Ok(Some(CheckedDocument { handle, header }))
}

/// A document's kind.
fn kind<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<Option<DocumentKind>, BackendError> {
    Ok(reader.integer(doc.into(), "Type", "Document.Type")?.map(DocumentKind::from_raw))
}

#[cfg(test)]
mod tests {
    use super::same_document;

    #[test]
    fn identity_is_proved_by_path_or_for_unsaved_documents_by_name() {
        let path = Some("C:\\Work\\A.par");
        assert!(same_document(Some("A.par"), path, Some("A.par"), Some("c:/work/a.PAR")));
        assert!(!same_document(Some("A.par"), path, Some("A.par"), Some("C:\\Other\\A.par")));
        assert!(!same_document(Some("A.par"), path, Some("A.par"), Some("")));
        assert!(!same_document(Some("A.par"), path, Some("A.par"), None));
        assert!(same_document(Some("Part1"), Some(""), Some("part1"), Some("")));
        assert!(!same_document(Some("Part1"), Some(""), Some("Part2"), Some("")));
        assert!(!same_document(Some("Part1"), Some(""), Some("Part1"), Some("C:\\W\\Part1.par")));
        assert!(!same_document(None, Some(""), Some("Part1"), Some("")));
        assert!(!same_document(Some("A.par"), None, Some("A.par"), Some("C:\\A.par")));
    }
}
