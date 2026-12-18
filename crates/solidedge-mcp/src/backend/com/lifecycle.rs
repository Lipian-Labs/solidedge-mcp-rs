// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of `se_open`, `se_save` and `se_close`, on the session registry (see
//! `backend::lifecycle` for the rules and the dialogs they avoid). `se_export` shares the
//! registered-document lookup (`identify`) and `with_note`.
//!
//! # Members used
//!
//! All checked in the API index built from the installed type libraries. Application:
//! `Documents` (get). Documents: `Count`, `Item(index)` as `se_documents` reads them, and
//! `Open(filename)` (method; only the first argument is sent). Document: `Name`, `FullName`,
//! `Path`, `Type`, `ReadOnly`, `Dirty` (gets); `Save()`, `SaveAs(newname)` and
//! `Close(savechanges)` (methods; `Close` always gets false). `DisplayAlerts` is never put
//! here; the alerts guard turns it off around `se_open` only when the call asks for it.
//!
//! A registered document the user closed answers its first read with the object gone, which
//! the reader reports as not found: it is then dropped from the registry.

use se_com::automation::{Handle, Target, Value};

use super::modeling::Registry;
use super::{Act, Automation, BackendError, ListOptions, Reader, read_documents};
use crate::backend::lifecycle::{
    CloseSpec, Closed, DocumentRefusal, MAX_DOCUMENTS_SCANNED, OpenSpec, Opened, Outcome, SaveSpec,
    Saved, file_size, kind_from_extension, own_file_on_network, still_free,
};
use crate::backend::modeling::{DocId, MAX_DOCUMENTS};
use crate::backend::{DocumentKind, DocumentList};
use crate::live::{MAX_PATH_CHARS, safe_text, same_file_name};

/// What a timed-out `Documents.Open` may still do.
const OPEN_MAY_FINISH: &str = "Solid Edge may still open the file, or show a dialog; it is \
                               not registered, so look at se_documents before calling again";
/// What an error after `Documents.Open` returned says.
const OPENED_NOT_REGISTERED: &str = "the file was opened in Solid Edge but is not registered";
/// What an error after `Close` returned says.
const CLOSED_ALREADY: &str = "the document was closed and is no longer registered";

/// Whether a full path (`Some("")`: never saved) names the file of `spec`.
fn names_file(full: Option<&str>, spec: &OpenSpec) -> bool {
    full.is_some_and(|f| {
        !f.is_empty() && (same_file_name(f, &spec.path) || same_file_name(f, &spec.given))
    })
}

/// `note` added to what an error says, whatever its kind.
pub(super) fn with_note(error: BackendError, note: &str) -> BackendError {
    match error {
        BackendError::Failed { cause } => {
            BackendError::Failed { cause: format!("{cause} ({note})") }
        }
        BackendError::Timeout { what, waited } => {
            BackendError::Timeout { what: format!("{what} ({note})"), waited }
        }
        BackendError::NotFound { what } => {
            BackendError::NotFound { what: format!("{what} ({note})") }
        }
        other => other,
    }
}

/// The error for a registered document the user closed, now dropped from the registry.
fn gone(id: DocId) -> BackendError {
    BackendError::NotFound {
        what: format!("document {id}: it was closed in Solid Edge and is no longer registered"),
    }
}

/// Take document `id` and its sketches out of the registry and release their handles.
fn drop_doc<A: Automation>(reader: &mut Reader<'_, A>, registry: &mut Registry, id: DocId) {
    for handle in registry.remove_doc(id) {
        reader.release(handle);
    }
}

/// A registered document read for the first time in a call: its handle, name and full path
/// (`Some("")`: never saved). One the user closed is dropped from the registry.
pub(super) struct Identified {
    pub(super) handle: Handle,
    pub(super) name: Option<String>,
    pub(super) full: Option<String>,
}

/// Read registered document `id`'s identity; an object gone drops it from the registry.
pub(super) fn identify<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    id: DocId,
) -> Result<Identified, BackendError> {
    let handle = registry.entry(id)?.handle;
    match reader.identity(handle, "Document") {
        Ok((name, full)) => Ok(Identified { handle, name, full }),
        Err(BackendError::NotFound { .. }) => {
            drop_doc(reader, registry, id);
            Err(gone(id))
        }
        Err(e) => Err(e),
    }
}

/// `se_open`: see [`Backend::document_open`](crate::backend::Backend::document_open).
pub(super) fn open<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &OpenSpec,
) -> Result<Outcome<Opened>, BackendError> {
    if let Some(found) = registered_already(reader, registry, spec)? {
        return Ok(Ok(found));
    }
    if registry.document_count() >= MAX_DOCUMENTS {
        return Ok(Err(DocumentRefusal::RegistryFull));
    }
    let options = ListOptions { offset: 0, limit: MAX_DOCUMENTS_SCANNED, with_paths: true };
    let list = read_documents(reader, options)?;
    if let Some(refusal) = open_elsewhere(&list, spec) {
        return Ok(Err(refusal));
    }
    let (doc, after) = send_open(reader, spec)?;
    let full_path = Opening { spec, doc, before: list.total, after }.check(reader)?;
    let (kind, read_only) =
        describe(reader, doc, &spec.path).map_err(|e| with_note(e, OPENED_NOT_REGISTERED))?;
    reader.keep(doc);
    let id = registry.add_opened(doc, kind);
    Ok(Ok(Opened { id, kind, read_only, full_path, already: false }))
}

/// The registered document whose file is `spec`'s, re-read; registered documents found
/// closed on the way are dropped.
fn registered_already<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &OpenSpec,
) -> Result<Option<Opened>, BackendError> {
    for entry in registry.entries() {
        let full = match reader.identity(entry.handle, "Document") {
            Ok((_, full)) => full,
            Err(BackendError::NotFound { .. }) => {
                drop_doc(reader, registry, entry.id);
                continue;
            }
            Err(e) => return Err(e),
        };
        if names_file(full.as_deref(), spec) {
            let target = Target::from(entry.handle);
            let read_only = reader.boolean(target, "ReadOnly", "Document.ReadOnly")?;
            let full_path = full.unwrap_or_default();
            let (id, kind) = (entry.id, entry.kind);
            return Ok(Some(Opened { id, kind, read_only, full_path, already: true }));
        }
    }
    Ok(None)
}

/// The refusal when the file is open already, or when the list does not show every open
/// document's path.
fn open_elsewhere(list: &DocumentList, spec: &OpenSpec) -> Option<DocumentRefusal> {
    if list.items.iter().any(|d| names_file(d.full_path.as_deref(), spec)) {
        return Some(DocumentRefusal::OpenElsewhere);
    }
    let read = list.items.iter().filter(|d| d.full_path.is_some()).count();
    if !list.is_complete() || read != list.total {
        return Some(DocumentRefusal::PartialList { total: list.total, read });
    }
    None
}

/// `Documents.Open(path)`, then the document count; the document's handle stays recorded.
fn send_open<A: Automation>(
    reader: &mut Reader<'_, A>,
    spec: &OpenSpec,
) -> Result<(Handle, Option<usize>), BackendError> {
    let documents = reader.documents()?;
    let path = [Value::Str(spec.path.clone())];
    let answer = reader
        .act(Act::Call, documents.into(), "Open", &path, "Documents.Open")
        .map_err(|e| with_note(e, OPEN_MAY_FINISH))?;
    let count = reader.count(documents).map_err(|e| with_note(e, OPENED_NOT_REGISTERED))?;
    reader.release(documents);
    match answer {
        Value::Object(doc) => Ok((doc, count)),
        _ => Err(BackendError::Failed {
            cause: "Documents.Open answered no document; nothing was registered".to_owned(),
        }),
    }
}

/// A document `Documents.Open` answered, with the document count before and after.
struct Opening<'s> {
    spec: &'s OpenSpec,
    doc: Handle,
    before: usize,
    after: Option<usize>,
}

impl Opening<'_> {
    /// The document's full path, when it is the file asked for and the count went up by one;
    /// else it is released, not registered, and the error says why.
    fn check<A: Automation>(&self, reader: &mut Reader<'_, A>) -> Result<String, BackendError> {
        let (_, full) = reader
            .identity(self.doc, "Document")
            .map_err(|e| with_note(e, OPENED_NOT_REGISTERED))?;
        let count_ok = self.after == self.before.checked_add(1);
        if count_ok && names_file(full.as_deref(), self.spec) {
            return Ok(full.unwrap_or_default());
        }
        reader.release(self.doc);
        let shown = full.map_or_else(
            || "no full path".to_owned(),
            |f| format!("\"{}\"", safe_text(&f, MAX_PATH_CHARS)),
        );
        let count = self.after.map_or_else(|| "unknown".to_owned(), |n| n.to_string());
        Err(BackendError::Failed {
            cause: format!(
                "Documents.Open answered a document with {shown}, and the document count went \
                 from {} to {count}; it is not the new document asked for, so it was not \
                 registered (look at se_documents)",
                self.before
            ),
        })
    }
}

/// The kind of an opened document (Solid Edge's, else the extension of `path`) and whether
/// it is read-only.
fn describe<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    path: &str,
) -> Result<(DocumentKind, Option<bool>), BackendError> {
    let target = Target::from(doc);
    let answered = reader.integer(target, "Type", "Document.Type")?.map(DocumentKind::from_raw);
    let kind = answered.or_else(|| kind_from_extension(path)).unwrap_or(DocumentKind::Unspecified);
    let read_only = reader.boolean(target, "ReadOnly", "Document.ReadOnly")?;
    Ok((kind, read_only))
}

/// `se_save`: see [`Backend::document_save`](crate::backend::Backend::document_save).
pub(super) fn save<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &SaveSpec,
) -> Result<Outcome<Saved>, BackendError> {
    let Identified { handle: doc, full, .. } = identify(reader, registry, spec.document)?;
    let read_only = reader.boolean(doc.into(), "ReadOnly", "Document.ReadOnly")?;
    let target = match &spec.target {
        Some(target) => still_free(target).map(|()| target.clone()),
        None => own_file(full.as_deref(), read_only),
    };
    let expected = match target {
        Ok(path) => path,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let (member, args, what) = match &spec.target {
        Some(target) => ("SaveAs", vec![Value::Str(target.clone())], "Document.SaveAs"),
        None => ("Save", Vec::new(), "Document.Save"),
    };
    reader.act(Act::Call, doc.into(), member, &args, what)?;
    let dirty = reader.boolean(doc.into(), "Dirty", "Document.Dirty")?;
    let (_, full_path) = reader.identity(doc, "Document")?;
    let file_bytes = file_size(&expected);
    let saved_as = spec.target.is_some();
    Ok(Ok(Saved { document: spec.document, saved_as, expected, dirty, full_path, file_bytes }))
}

/// The document's own file, when `Save` may write it: saved before, not read-only, not on a
/// network drive.
fn own_file(full: Option<&str>, read_only: Option<bool>) -> Result<String, DocumentRefusal> {
    let path = match full {
        None => return Err(DocumentRefusal::PathUnknown),
        Some("") => return Err(DocumentRefusal::NeverSaved),
        Some(path) => path,
    };
    match read_only {
        Some(false) => {}
        Some(true) => return Err(DocumentRefusal::ReadOnly { known: true }),
        None => return Err(DocumentRefusal::ReadOnly { known: false }),
    }
    if own_file_on_network(path) {
        return Err(DocumentRefusal::OnNetwork);
    }
    Ok(path.to_owned())
}

/// `se_close`: see [`Backend::document_close`](crate::backend::Backend::document_close).
pub(super) fn close<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &CloseSpec,
) -> Result<Outcome<Closed>, BackendError> {
    let Identified { handle: doc, name, full: full_path } =
        identify(reader, registry, spec.document)?;
    let had_changes = reader.boolean(doc.into(), "Dirty", "Document.Dirty")?;
    if !spec.discard && had_changes != Some(false) {
        return Ok(Err(DocumentRefusal::Unsaved { known: had_changes.is_some() }));
    }
    let documents = reader.documents()?;
    let count_before = reader.count(documents)?;
    reader.act(Act::Call, doc.into(), "Close", &[Value::Bool(false)], "Document.Close")?;
    drop_doc(reader, registry, spec.document);
    let count_after = reader.count(documents).map_err(|e| with_note(e, CLOSED_ALREADY))?;
    reader.release(documents);
    let document = spec.document;
    Ok(Ok(Closed { document, name, full_path, had_changes, count_before, count_after }))
}

#[cfg(test)]
mod tests;
