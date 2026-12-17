// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM reader of `se_selection`. The document comes from
//! [`checked_document`](super::document::checked_document), and the selection is read from the
//! handle it returns, so the check and the read are bound to one object.
//!
//! # Members used
//!
//! The document check's members (see `document.rs`), then all checked in the API index built
//! from the installed type libraries. Document: `SelectSet` (read-only property, returns the
//! document's current selection set; declared on the part, sheet metal, weldment, assembly and
//! draft documents and the generic document interface). The selection set: `Count`
//! (read-only property, `long`) and `Item(Index)` (a METHOD returning `IDispatch*`, called as
//! one, 1-based). A selected object, late-bound: `Type` and `Name` (gets; every `Type` and
//! `Name` the index lists is a property, never a method). The selection set's other methods
//! (`Add`, `Remove`, `RemoveAll`, `AddAll`, `Copy`, `Cut`, `Delete` and the display ones)
//! change the selection or the model and are never called. Nothing is put, saved or
//! activated.
//!
//! The session can also report an object's type name through its type information, but the
//! backend's [`Automation`] seam does not offer that call, so it is not used here.

use se_com::automation::Target;

use super::document::checked_document;
use super::properties::{count, item, text};
use super::{Automation, Object, Reader};
use crate::backend::properties::{DocumentRead, Page};
use crate::backend::selection::{SelectedItem, Selection, reads_selection};
use crate::backend::{BackendError, DocumentRef};

pub(super) fn read_selection<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    page: Page,
) -> Result<DocumentRead<Selection>, BackendError> {
    let Some(doc) = checked_document(reader, target)? else {
        return Ok(DocumentRead::NoActiveDocument);
    };
    let document = doc.header;
    if !reads_selection(document.kind) {
        reader.release(doc.handle);
        return Ok(DocumentRead::WrongKind { document });
    }
    let set = reader.object(doc.handle.into(), "SelectSet", "Document.SelectSet")?;
    reader.release(doc.handle);
    let Object::Some(set) = set else {
        return Err(BackendError::Unsupported {
            what: "the document's selection (SelectSet)".to_owned(),
        });
    };
    let total = count(reader, set, "SelectSet.Count")?.ok_or_else(|| {
        BackendError::Unsupported { what: "the number of selected objects (Count)".to_owned() }
    })?;
    let start = page.offset.min(total);
    let end = start.saturating_add(page.limit).min(total);
    let mut selection = Selection { total, offset: page.offset, ..Selection::default() };
    for position in start..end {
        let info = match item(reader, set, position, "SelectSet.Item")? {
            Some(object) => {
                let t = Target::from(object);
                let type_number = reader.integer(t, "Type", "SelectedObject.Type")?;
                let name = text(reader, t, "Name", "SelectedObject.Name")?;
                reader.release(object);
                SelectedItem { position, read: true, type_number, name }
            }
            None => {
                selection.unreadable = selection.unreadable.saturating_add(1);
                SelectedItem { position, ..SelectedItem::default() }
            }
        };
        selection.items.push(info);
    }
    reader.release(set);
    Ok(DocumentRead::Read { document, data: selection })
}

#[cfg(test)]
mod tests;
