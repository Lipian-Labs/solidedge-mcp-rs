// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drawing`: a new draft document with the standard views of a part the modeling tools
//! created, a picture of its sheet and, when asked, a PDF copy.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 (lengths in metres):
//!
//! - Part: `Models` -> `Count` (a part without a model has no body to draw) and `FullName`
//!   (an unsaved part answers its title, which `ModelLinks.Add` takes).
//! - `Documents.Add("SolidEdge.DraftDocument")` (method) -> the draft; `Name`, `ActiveSheet`,
//!   `Sheets` (gets), `Sheets.Count`, `Sheets.Item(i)` -> `Name`.
//! - `Sheet.SheetSetup` -> `SheetSizeOption` (put), `SheetWidth`, `SheetHeight` (gets);
//!   `Sheet.Background` (put, the background sheet whose name holds `B-Sheet` and so on).
//! - `DraftDocument.ModelLinks.Add(name)` -> the link; `Sheet.DrawingViews` ->
//!   `AddPartView(link, orientation, scale, x, y, 0)` and `AddByFold(view, direction, x, y)`
//!   (methods) -> a `DrawingView`.
//! - `DrawingView`: `CropLeft`, `CropRight`, `CropTop`, `CropBottom` (gets), `ScaleFactor`
//!   (put), `SetOrigin(x, y)` and `RetrieveDimensions()` (methods); `Sheet.Dimensions.Count`.
//! - `DraftDocument.Windows` -> `Item(1)` (the draft's own window) -> `Fit()`, `SaveAsImage(path)`.
//! - `DraftDocument.SaveCopyAs(path)`: a PDF copy; the draft stays unsaved.
//!
//! No handle of the draft is kept past the call: the registry only counts the drafts. Every
//! error after `Documents.Add` says the draft was added and is still open (issue 64).

use se_com::automation::{Handle, Value};

use super::modeling::Registry;
use super::{Act, Automation, Reader};
use crate::backend::BackendError;
use crate::backend::drawing::{
    DRAFT_LEFT_OPEN, DRAFT_PROG_ID, DrawingDone, DrawingSpec, MAX_DRAFTS, Room,
};
use crate::backend::modeling::{DocId, Needs};

/// Add a draft with the views of `spec`'s part, picture it and write the PDF asked for.
pub(super) fn drawing<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &mut Registry,
    spec: &DrawingSpec,
) -> Result<DrawingDone, BackendError> {
    if registry.draft_count() >= MAX_DRAFTS {
        return Err(BackendError::Failed {
            cause: format!("this session already added {MAX_DRAFTS} drafts; no more are added"),
        });
    }
    let part = registry.doc(spec.document, Needs::Part)?;
    let model = model_name(reader, part, spec.document)?;
    let draft = add_draft(reader).inspect_err(|e| {
        // Solid Edge may still add it after the wait ended, so it counts.
        if matches!(e, BackendError::Timeout { .. }) {
            registry.add_draft();
        }
    })?;
    // Counted at once: the draft exists now, whatever happens below.
    registry.add_draft();
    let done = fill(reader, draft, (&model, spec)).map_err(left_open);
    reader.release(draft);
    done
}

/// The part's `FullName` for a model link, after a check that it has a body.
fn model_name<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: Handle,
    document: DocId,
) -> Result<String, BackendError> {
    let what = "PartDocument.Models";
    let models = obj(reader.act(Act::Get, part.into(), "Models", &[], what)?, what)?;
    let count = reader.integer(models.into(), "Count", "Models.Count")?;
    reader.release(models);
    if count.is_none_or(|n| n < 1) {
        return Err(BackendError::NotFound {
            what: format!(
                "a body to draw in {document} (it has no solid yet; make one with se_extrude or \
                 se_revolve first)"
            ),
        });
    }
    match reader.string(part.into(), "FullName", "PartDocument.FullName")? {
        Some(name) if !name.is_empty() => Ok(name),
        _ => Err(BackendError::Unsupported {
            what: format!("the name of {document} for a model link (PartDocument.FullName)"),
        }),
    }
}

/// `Documents.Add` of a draft.
fn add_draft<A: Automation>(reader: &mut Reader<'_, A>) -> Result<Handle, BackendError> {
    let documents = reader.documents()?;
    let args = [Value::Str(DRAFT_PROG_ID.to_owned())];
    let added = reader.act(Act::Call, documents.into(), "Add", &args, "Documents.Add");
    reader.release(documents);
    obj(added?, "Documents.Add")
}

/// Everything after the draft was added: the sheet, the views, the picture and the PDF.
fn fill<A: Automation>(
    reader: &mut Reader<'_, A>,
    draft: Handle,
    (model, spec): (&str, &DrawingSpec),
) -> Result<DrawingDone, BackendError> {
    let name = reader.string(draft.into(), "Name", "DraftDocument.Name")?;
    let what = "DraftDocument.ActiveSheet";
    let sheet = obj(reader.act(Act::Get, draft.into(), "ActiveSheet", &[], what)?, what)?;
    let (sheet_size, background) = sheet::set_up(reader, (draft, sheet), spec.sheet)?;
    let sheet_size = sheet_size.filter(|(w, h)| *w > 0.0 && *h > 0.0);
    let (width, height) = sheet_size.unwrap_or_else(|| spec.sheet.nominal());
    let job = views::Job { model, spec, room: Room { width, height } };
    let placed = views::place(reader, (draft, sheet), &job)?;
    reader.release(sheet);
    let image = output::picture(reader, draft, crate::backend::view::picture_folder())?;
    if let Some(path) = &spec.pdf {
        output::pdf(reader, draft, (path, crate::backend::view::picture_folder()))?;
    }
    Ok(DrawingDone {
        name,
        sheet_size,
        background,
        placement: placed.placement,
        views: placed.views,
        dimensions: placed.dimensions,
        pdf: spec.pdf.clone(),
        image,
    })
}

/// The object a member answered, or a failure naming it.
fn obj(value: Value, what: &str) -> Result<Handle, BackendError> {
    value
        .as_handle()
        .ok_or_else(|| BackendError::Failed { cause: format!("{what} answered no object") })
}

/// `error` with the note that the new draft is still open.
fn left_open(error: BackendError) -> BackendError {
    let note = |text: String| format!("{text} ({DRAFT_LEFT_OPEN})");
    match error {
        BackendError::NotRunning { detail } => BackendError::NotRunning { detail: note(detail) },
        BackendError::Busy { detail } => BackendError::Busy { detail: note(detail) },
        BackendError::Timeout { what, waited } => {
            BackendError::Timeout { what: note(what), waited }
        }
        BackendError::Disconnected { detail } => {
            BackendError::Disconnected { detail: note(detail) }
        }
        BackendError::NotFound { what } => BackendError::NotFound { what: note(what) },
        BackendError::Unsupported { what } => BackendError::Unsupported { what: note(what) },
        BackendError::Failed { cause } => BackendError::Failed { cause: note(cause) },
    }
}

mod output;
mod sheet;
mod views;

#[cfg(test)]
mod tests;
