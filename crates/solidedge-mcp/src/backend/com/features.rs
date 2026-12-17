// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM reader of `se_features`. The document comes from
//! [`checked_document`](super::document::checked_document), and the feature list is read from
//! the handle it returns, so the check and the read are bound to one object.
//!
//! # Members used
//!
//! The document check's members (see `document.rs`), then all checked in the API index built
//! from the installed type libraries. Part and sheet metal document: `DesignEdgebarFeatures`
//! (read-only property returning the edge bar's feature collection; why this collection is
//! in `backend/features.rs`). The collection: `Count` (read-only property, `long`) and
//! `Item(index)` (a METHOD returning `IDispatch*`, called as one, 1-based). A feature,
//! late-bound: `Name` (property, `BSTR`; read-write, only read), `Type` (read-only property,
//! the feature-type enumeration), `Status` (read-only property, the feature-status
//! enumeration; its one parameter is an optional out-value, not passed), `Suppress`
//! (property, `VARIANT_BOOL`; read-write, only read) and `ModelingModeType` (read-only
//! property, the modeling-mode enumeration). No `Name`, `Type`, `Status`, `Suppress` or
//! `ModelingModeType` in the index is a method or has a required parameter. Nothing is put,
//! saved or activated.

use se_com::automation::{Handle, Target};

use super::document::checked_document;
use super::properties::{count, item, text};
use super::{Automation, Object, Reader};
use crate::backend::features::{
    FeatureInfo, FeatureList, FeatureStatus, ModelingMode, reads_features,
};
use crate::backend::properties::{DocumentRead, Page};
use crate::backend::{BackendError, DocumentRef};

pub(super) fn read_features<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    page: Page,
) -> Result<DocumentRead<FeatureList>, BackendError> {
    let Some(doc) = checked_document(reader, target)? else {
        return Ok(DocumentRead::NoActiveDocument);
    };
    let document = doc.header;
    if !reads_features(document.kind) {
        reader.release(doc.handle);
        return Ok(DocumentRead::WrongKind { document });
    }
    let features = reader.object(
        doc.handle.into(),
        "DesignEdgebarFeatures",
        "Document.DesignEdgebarFeatures",
    )?;
    reader.release(doc.handle);
    let Object::Some(features) = features else {
        return Err(BackendError::Unsupported {
            what: "the document's ordered feature list (DesignEdgebarFeatures)".to_owned(),
        });
    };
    let total = count(reader, features, "EdgebarFeatures.Count")?.ok_or_else(|| {
        BackendError::Unsupported { what: "the number of features (Count)".to_owned() }
    })?;
    let start = page.offset.min(total);
    let end = start.saturating_add(page.limit).min(total);
    let mut list = FeatureList { total, offset: page.offset, ..FeatureList::default() };
    for position in start..end {
        let info = match item(reader, features, position, "EdgebarFeatures.Item")? {
            Some(feature) => {
                let info = feature_info(reader, feature, position)?;
                reader.release(feature);
                info
            }
            None => {
                list.unreadable = list.unreadable.saturating_add(1);
                FeatureInfo { position, ..FeatureInfo::default() }
            }
        };
        list.items.push(info);
    }
    reader.release(features);
    Ok(DocumentRead::Read { document, data: list })
}

/// One feature's fields (the caller releases `feature`).
pub(super) fn feature_info<A: Automation>(
    reader: &mut Reader<'_, A>,
    feature: Handle,
    position: usize,
) -> Result<FeatureInfo, BackendError> {
    let t = Target::from(feature);
    let name = text(reader, t, "Name", "Feature.Name")?;
    let type_number = reader.integer(t, "Type", "Feature.Type")?;
    let status = reader.integer(t, "Status", "Feature.Status")?.map(FeatureStatus::from_raw);
    let suppressed = reader.boolean(t, "Suppress", "Feature.Suppress")?;
    let mode = reader
        .integer(t, "ModelingModeType", "Feature.ModelingModeType")?
        .map(ModelingMode::from_raw);
    Ok(FeatureInfo { position, read: true, name, type_number, status, suppressed, mode })
}
