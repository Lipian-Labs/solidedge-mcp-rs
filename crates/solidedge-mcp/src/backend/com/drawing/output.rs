// SPDX-License-Identifier: MIT OR Apache-2.0
//! What leaves the draft: a picture of its window, through a [`TempImage`] deleted before the
//! call returns (Solid Edge picks the size, about 2560 x 944 measured, read from the PNG
//! header), and a PDF copy (`SaveCopyAs`), only to a path checked again right before.

use std::path::{Path, PathBuf};

use se_com::automation::{Handle, Target, Value};

use super::obj;
use crate::backend::BackendError;
use crate::backend::com::view::hide;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::drawing::pdf_still_free;
use crate::backend::view::{MAX_IMAGE_BYTES, TempImage, ViewImage};

/// The chunk type a PNG file's first chunk has, holding its width and height.
const PNG_HEADER: &[u8; 4] = b"IHDR";

/// Fit the active window (the new draft's) and save it as a picture through a new file in
/// `folder`.
pub(super) fn picture<A: Automation>(
    reader: &mut Reader<'_, A>,
    folder: PathBuf,
) -> Result<ViewImage, BackendError> {
    let what = "Application.ActiveWindow";
    let window = obj(reader.act(Act::Get, Target::Root, "ActiveWindow", &[], what)?, what)?;
    let image = save(reader, window, folder);
    reader.release(window);
    image
}

fn save<A: Automation>(
    reader: &mut Reader<'_, A>,
    window: Handle,
    folder: PathBuf,
) -> Result<ViewImage, BackendError> {
    reader.act(Act::Call, window.into(), "Fit", &[], "Window.Fit")?;
    // Dropped on every path below, deleting the file and its folder.
    let file = TempImage::in_folder(folder)?;
    let Some(path) = file.path().to_str().map(str::to_owned) else {
        return Err(BackendError::Failed {
            cause: "the temporary folder's path is not valid Unicode".to_owned(),
        });
    };
    let args = [Value::Str(path.clone())];
    reader
        .act(Act::Call, window.into(), "SaveAsImage", &args, "Window.SaveAsImage")
        .map_err(|e| hide(e, &path))?;
    let png = file.read_png(MAX_IMAGE_BYTES)?;
    let Some((width, height)) = png_size(&png) else {
        return Err(BackendError::Failed {
            cause: "the picture Solid Edge saved has no readable size".to_owned(),
        });
    };
    Ok(ViewImage { png, width, height })
}

/// The width and height a PNG file's header gives.
pub(super) fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.get(12..16)? != PNG_HEADER {
        return None;
    }
    let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?);
    Some((width, height))
}

/// Write a PDF copy of the draft to `path`, which must still not exist; then it must.
pub(super) fn pdf<A: Automation>(
    reader: &mut Reader<'_, A>,
    draft: Handle,
    path: &Path,
) -> Result<(), BackendError> {
    pdf_still_free(path)?;
    let Some(text) = path.to_str() else {
        return Err(BackendError::Failed { cause: "the PDF path is not valid Unicode".to_owned() });
    };
    let args = [Value::Str(text.to_owned())];
    reader.act(Act::Call, draft.into(), "SaveCopyAs", &args, "DraftDocument.SaveCopyAs")?;
    match path.try_exists() {
        Ok(true) => Ok(()),
        _ => Err(BackendError::Failed {
            cause: "Solid Edge answered DraftDocument.SaveCopyAs, but no PDF file is at the path"
                .to_owned(),
        }),
    }
}
