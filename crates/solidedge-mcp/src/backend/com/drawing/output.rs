// SPDX-License-Identifier: MIT OR Apache-2.0
//! What leaves the draft: a picture of its window, through a [`TempImage`] deleted before the
//! call returns (Solid Edge picks the size, about 2560 x 944 measured, read from the PNG
//! header), and a PDF copy (`SaveCopyAs`), saved to a temporary file and then copied to a path
//! that must not exist.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use se_com::automation::{Handle, Value};

use super::obj;
use crate::backend::BackendError;
use crate::backend::com::properties::item;
use crate::backend::com::view::hide;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::drawing::pdf_still_free;
use crate::backend::view::{MAX_IMAGE_BYTES, TempImage, ViewImage};

/// The chunk type a PNG file's first chunk has, holding its width and height.
const PNG_HEADER: &[u8; 4] = b"IHDR";

/// Fit the draft's own first window and save it as a picture through a new file in `folder`.
/// Not the active window: the user may have clicked another document meanwhile (the draft's
/// window saves its picture while another document is active, measured).
pub(super) fn picture<A: Automation>(
    reader: &mut Reader<'_, A>,
    draft: Handle,
    folder: PathBuf,
) -> Result<ViewImage, BackendError> {
    let what = "DraftDocument.Windows";
    let windows = obj(reader.act(Act::Get, draft.into(), "Windows", &[], what)?, what)?;
    let first = item(reader, windows, 0, "Windows.Item");
    reader.release(windows);
    let Some(window) = first? else {
        return Err(BackendError::Unsupported {
            what: "a window showing the new draft (it has none that answers)".to_owned(),
        });
    };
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

/// Write a PDF copy of the draft to `path`, which must not exist. Solid Edge asks in a dialog
/// before it overwrites a file and waits for the answer, so it never gets `path`: it saves to a
/// new file in `folder`, which is then copied to `path`, created only if it still does not exist.
pub(super) fn pdf<A: Automation>(
    reader: &mut Reader<'_, A>,
    draft: Handle,
    (path, folder): (&Path, PathBuf),
) -> Result<(), BackendError> {
    pdf_still_free(path)?;
    // Dropped on every path below, deleting the file and its folder.
    let file = TempImage::with_extension(folder, "pdf")?;
    let Some(text) = file.path().to_str().map(str::to_owned) else {
        return Err(BackendError::Failed {
            cause: "the temporary folder's path is not valid Unicode".to_owned(),
        });
    };
    let args = [Value::Str(text.clone())];
    reader
        .act(Act::Call, draft.into(), "SaveCopyAs", &args, "DraftDocument.SaveCopyAs")
        .map_err(|e| hide(e, &text))?;
    publish(file.path(), path)
}

/// Copy the saved PDF to `path`, which is created here and never overwritten; a copy that stops
/// partway is deleted again.
fn publish(saved: &Path, path: &Path) -> Result<(), BackendError> {
    let mut source = File::open(saved).map_err(|_| BackendError::Failed {
        cause: "Solid Edge answered DraftDocument.SaveCopyAs, but wrote no PDF file".to_owned(),
    })?;
    let mut target = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(target) => target,
        Err(e) => {
            // Says it in the usual words when a file appeared there meanwhile.
            pdf_still_free(path)?;
            return Err(BackendError::Failed {
                cause: format!("the PDF file could not be created ({})", e.kind()),
            });
        }
    };
    if let Err(e) = std::io::copy(&mut source, &mut target) {
        drop(target);
        // This call created the file, so removing it takes nothing of anyone else's.
        let _ = std::fs::remove_file(path);
        return Err(BackendError::Failed {
            cause: format!("the PDF file could not be written ({})", e.kind()),
        });
    }
    Ok(())
}
