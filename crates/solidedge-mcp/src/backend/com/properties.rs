// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM readers of `se_properties`, and what `se_variables` shares with them: finding the
//! document a call names, method calls whose objects are recorded, and values in the value
//! model's terms.
//!
//! # Members used
//!
//! All checked as read-only in the API index built from the installed type libraries.
//! Application: `ActiveDocument`, `Documents` (gets). Documents: `Count` (get), `Item(index)`
//! ([`Reader::item`]'s get-then-call). Document: `Name`, `FullName`, `Path`, `Type`,
//! `Properties` (gets). The property sets collection and a property set: `Count`, `Name`
//! (gets) and `Item(index)`, which the type libraries declare as a METHOD and which is called
//! as one, 1-based (measured on Solid Edge 2026: index 0 is refused). A property: `Name` and
//! `Value` (gets). Nothing is put, saved or activated.

use se_com::automation::{AutomationError, Handle, Target, Value};

use super::{Automation, Object, Reader, degrades, fatal};
use crate::backend::properties::{
    DocumentHeader, DocumentRead, DocumentRef, FieldValue, MAX_DOCUMENTS_SEARCHED,
    MAX_SETS_SEARCHED, Page, PropertyInfo, PropertyList, PropertySetInfo, PropertySetList,
    SetLookup, Text, reads_properties, same_name,
};
use crate::backend::{BackendError, DocumentKind};
use crate::live::{MAX_NAME_CHARS, MAX_PATH_CHARS, safe_text, same_file_name};

/// A document found for a call: its handle (recorded by the reader) and what it is.
pub(super) struct OpenDocument {
    pub(super) handle: Handle,
    pub(super) header: DocumentHeader,
}

/// A method call whose objects are recorded. `Ok(None)` when the member was not answered.
pub(super) fn call_value<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Target,
    member: &str,
    args: &[Value],
    what: &str,
) -> Result<Option<Value>, BackendError> {
    match reader.auto.call(target, member, args) {
        Ok(value) => {
            reader.track(&value);
            Ok(Some(value))
        }
        Err(e) if degrades(&e) => Ok(None),
        Err(e) => Err(fatal(e, what)),
    }
}

/// `collection.Item(index + 1)` as a method call: the object, `None` when not answered (or
/// not an object, which is released at the latest with the reader).
pub(super) fn item<A: Automation>(
    reader: &mut Reader<'_, A>,
    collection: Handle,
    index: usize,
    what: &str,
) -> Result<Option<Handle>, BackendError> {
    let number = i64::try_from(index).unwrap_or(i64::MAX).saturating_add(1);
    Ok(call_value(reader, collection.into(), "Item", &[Value::Int(number)], what)?
        .and_then(|v| v.as_handle()))
}

/// A string property, cut to the kept length.
pub(super) fn text<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Target,
    member: &str,
    what: &str,
) -> Result<Option<Text>, BackendError> {
    Ok(reader.string(target, member, what)?.map(|s| Text::new(&s)))
}

/// A `Count` property as a count.
pub(super) fn count<A: Automation>(
    reader: &mut Reader<'_, A>,
    collection: Handle,
    what: &str,
) -> Result<Option<usize>, BackendError> {
    Ok(reader.integer(collection.into(), "Count", what)?.and_then(|n| usize::try_from(n).ok()))
}

/// A property that holds a value of any type, in the value model's terms; a type the model
/// cannot convert is [`FieldValue::Unsupported`], never an error.
pub(super) fn field<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: Target,
    member: &str,
    what: &str,
) -> Result<FieldValue, BackendError> {
    match reader.auto.get(target, member, &[]) {
        Ok(value) => {
            reader.track(&value);
            Ok(field_value(reader, value))
        }
        Err(AutomationError::UnsupportedType { vartype, .. }) => {
            Ok(FieldValue::Unsupported(vartype))
        }
        Err(e) if degrades(&e) => Ok(FieldValue::Unknown),
        Err(e) => Err(fatal(e, what)),
    }
}

fn field_value<A: Automation>(reader: &mut Reader<'_, A>, value: Value) -> FieldValue {
    match value {
        Value::Empty | Value::Null | Value::Nothing => FieldValue::Empty,
        Value::Bool(b) => FieldValue::Boolean(b),
        Value::Int(n) => FieldValue::Integer(n),
        Value::Float(f) => FieldValue::Number(f),
        Value::Str(s) => FieldValue::Text(Text::new(&s)),
        Value::Date(d) => FieldValue::Date(d.0),
        Value::Currency(c) => FieldValue::Exact(c.to_string()),
        Value::Decimal(d) => FieldValue::Exact(d.to_string()),
        Value::Error(code) => FieldValue::Error(code),
        Value::Object(handle) => {
            reader.release(handle);
            FieldValue::Object
        }
        // Objects inside are recorded and released with the reader.
        Value::Array(items) => FieldValue::Array(items.len()),
    }
}

/// Name and kind of a document.
fn header<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<DocumentHeader, BackendError> {
    let name = reader.string(doc.into(), "Name", "Document.Name")?;
    let kind = reader.integer(doc.into(), "Type", "Document.Type")?.map(DocumentKind::from_raw);
    Ok(DocumentHeader { name, kind })
}

/// The document `target` names, `None` when it is the active one and none is active.
pub(super) fn open_document<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
) -> Result<Option<OpenDocument>, BackendError> {
    let documents = reader.documents()?;
    let count = reader.count(documents)?;
    if *target == DocumentRef::Active {
        reader.release(documents);
        if count == Some(0) {
            return Ok(None);
        }
        return match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
            Object::Nothing => Ok(None),
            Object::Unknown => {
                Err(BackendError::Unsupported { what: "the active document".to_owned() })
            }
            Object::Some(handle) => {
                Ok(Some(OpenDocument { handle, header: header(reader, handle)? }))
            }
        };
    }
    let total =
        count.ok_or_else(|| BackendError::Unsupported { what: "Documents.Count".to_owned() })?;
    let mut found = None;
    for index in 1..=total.min(MAX_DOCUMENTS_SEARCHED) {
        let Some(doc) = reader.item(documents, index)? else { continue };
        let hit = match target {
            DocumentRef::Path(path) => reader
                .string(doc.into(), "FullName", "Document.FullName")?
                .is_some_and(|full| full.contains(['\\', '/']) && same_file_name(&full, path)),
            DocumentRef::Unsaved(name) => {
                let named = reader
                    .string(doc.into(), "Name", "Document.Name")?
                    .is_some_and(|n| same_file_name(&n, name));
                named && reader.string(doc.into(), "Path", "Document.Path")?.as_deref() == Some("")
            }
            DocumentRef::Active => false,
        };
        if hit {
            found = Some(doc);
            break;
        }
        reader.release(doc);
    }
    reader.release(documents);
    let Some(handle) = found else {
        let what = match target {
            DocumentRef::Path(path) => format!(
                "an open document with the full path \"{}\" (it may have been closed)",
                safe_text(path, MAX_PATH_CHARS)
            ),
            DocumentRef::Unsaved(name) => format!(
                "an open document never saved named \"{}\" (it may have been closed or saved)",
                safe_text(name, MAX_NAME_CHARS)
            ),
            DocumentRef::Active => "the active document".to_owned(),
        };
        return Err(BackendError::NotFound { what });
    };
    Ok(Some(OpenDocument { handle, header: header(reader, handle)? }))
}

/// The document's property sets collection.
fn property_sets_of<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<(Handle, usize), BackendError> {
    let Object::Some(sets) = reader.object(doc.into(), "Properties", "Document.Properties")? else {
        return Err(BackendError::Unsupported {
            what: "the document's property sets (Properties)".to_owned(),
        });
    };
    let total = count(reader, sets, "PropertySets.Count")?.ok_or_else(|| {
        BackendError::Unsupported { what: "the number of property sets (Count)".to_owned() }
    })?;
    Ok((sets, total))
}

pub(super) fn read_property_sets<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    page: Page,
) -> Result<DocumentRead<PropertySetList>, BackendError> {
    let Some(doc) = open_document(reader, target)? else {
        return Ok(DocumentRead::NoActiveDocument);
    };
    let document = doc.header;
    if !reads_properties(document.kind) {
        reader.release(doc.handle);
        return Ok(DocumentRead::WrongKind { document });
    }
    let (sets, total) = property_sets_of(reader, doc.handle)?;
    reader.release(doc.handle);
    let start = page.offset.min(total);
    let end = start.saturating_add(page.limit).min(total);
    let mut list = PropertySetList { total, offset: page.offset, ..PropertySetList::default() };
    for index in start..end {
        let info = match item(reader, sets, index, "PropertySets.Item")? {
            Some(set) => {
                let name = text(reader, set.into(), "Name", "PropertySet.Name")?;
                let count = count(reader, set, "PropertySet.Count")?;
                reader.release(set);
                PropertySetInfo { name, count }
            }
            None => {
                list.unreadable = list.unreadable.saturating_add(1);
                PropertySetInfo::default()
            }
        };
        list.sets.push(info);
    }
    reader.release(sets);
    Ok(DocumentRead::Read { document, data: list })
}

pub(super) fn read_properties<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    set_name: &str,
    page: Page,
) -> Result<DocumentRead<SetLookup>, BackendError> {
    let Some(doc) = open_document(reader, target)? else {
        return Ok(DocumentRead::NoActiveDocument);
    };
    let document = doc.header;
    if !reads_properties(document.kind) {
        reader.release(doc.handle);
        return Ok(DocumentRead::WrongKind { document });
    }
    let (sets, total) = property_sets_of(reader, doc.handle)?;
    reader.release(doc.handle);
    let mut names = Vec::new();
    let mut found = None;
    for index in 0..total.min(MAX_SETS_SEARCHED) {
        let Some(set) = item(reader, sets, index, "PropertySets.Item")? else {
            names.push(None);
            continue;
        };
        let name = text(reader, set.into(), "Name", "PropertySet.Name")?;
        // A name cut on the way in cannot be compared whole.
        if name.as_ref().is_some_and(|n| !n.is_cut() && same_name(&n.text, set_name)) {
            found = Some((set, name));
            break;
        }
        reader.release(set);
        names.push(name);
    }
    reader.release(sets);
    let Some((set, name)) = found else {
        return Ok(DocumentRead::Read { document, data: SetLookup::Missing { names, total } });
    };
    let size = count(reader, set, "PropertySet.Count")?.ok_or_else(|| {
        BackendError::Unsupported { what: "the number of properties in the set (Count)".to_owned() }
    })?;
    let start = page.offset.min(size);
    let end = start.saturating_add(page.limit).min(size);
    let mut list = PropertyList {
        set: name,
        total: size,
        offset: page.offset,
        items: Vec::new(),
        unreadable: 0,
    };
    for index in start..end {
        let info = match item(reader, set, index, "PropertySet.Item")? {
            Some(property) => {
                let name = text(reader, property.into(), "Name", "Property.Name")?;
                let value = field(reader, property.into(), "Value", "Property.Value")?;
                reader.release(property);
                PropertyInfo { name, value }
            }
            None => {
                list.unreadable = list.unreadable.saturating_add(1);
                PropertyInfo { name: None, value: FieldValue::Unknown }
            }
        };
        list.items.push(info);
    }
    reader.release(set);
    Ok(DocumentRead::Read { document, data: SetLookup::Found(list) })
}

#[cfg(test)]
mod tests;
