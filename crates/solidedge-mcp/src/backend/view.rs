// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_view` (offered only in `full` mode), and the temporary file its
//! picture passes through.
//!
//! `se_view` shows a document the modeling tools created from a named view, fits the model in
//! the window and saves the window as a PNG picture. Solid Edge only saves to a file, so the
//! picture goes through [`TempImage`]: a file name that did not exist before, in a folder of
//! its own under the system's temporary folder, read back with a size cap and a PNG
//! signature check, and deleted with its folder when the guard is dropped, on every path. The
//! path never comes from the client and never appears in a result or an error text.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::BackendError;
use super::modeling::DocId;

/// The width of the picture, in pixels.
pub const IMAGE_WIDTH: u32 = 1280;
/// The height of the picture, in pixels.
pub const IMAGE_HEIGHT: u32 = 960;
/// The largest picture read back, in bytes (8 MiB). One of 1280 x 960 is about 70 to 120 KB.
pub const MAX_IMAGE_BYTES: u64 = 8_388_608;
/// The first eight bytes of every PNG file.
pub const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
/// How many file names are tried before giving up.
const MAX_NAME_TRIES: u32 = 16;

/// A named view of the window (`View.ApplyNamedView`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NamedView {
    /// The isometric view, the default.
    #[default]
    Iso,
    /// The dimetric view.
    Dimetric,
    /// The trimetric view.
    Trimetric,
    /// Looking down on the model.
    Top,
    /// Looking at the front.
    Front,
    /// Looking at the right side.
    Right,
}

impl NamedView {
    /// The name `View.ApplyNamedView` takes: `iso`, `dimetric`, `trimetric`, `top`, `front` or
    /// `right` (measured on Solid Edge 2026).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Iso => "iso",
            Self::Dimetric => "dimetric",
            Self::Trimetric => "trimetric",
            Self::Top => "top",
            Self::Front => "front",
            Self::Right => "right",
        }
    }
}

/// What `se_view` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewSpec {
    /// A document the modeling tools created.
    pub document: DocId,
    /// The view to show.
    pub view: NamedView,
}

/// The picture of a window, checked to start with the PNG signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewImage {
    /// The PNG file's bytes.
    pub png: Vec<u8>,
    /// Its width in pixels, as asked.
    pub width: u32,
    /// Its height in pixels, as asked.
    pub height: u32,
}

/// The counter that keeps file names of one process apart.
static NEXT_NAME: AtomicU64 = AtomicU64::new(0);

/// The counter that keeps the picture folders of one process apart.
static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

/// A folder for one picture under the system's temporary folder. Each call answers another
/// one, so a picture deleted with its folder never takes the folder of another picture away.
#[must_use]
pub(crate) fn picture_folder() -> PathBuf {
    let number = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("solidedge-mcp-view-{}-{number}", std::process::id()))
}

/// A failure of the temporary file, without its path.
fn file_error(what: &str, error: &std::io::Error) -> BackendError {
    BackendError::Failed { cause: format!("{what} ({})", error.kind()) }
}

/// A file that did not exist before (a picture, or a PDF on its way), deleted with its folder when dropped. The folder
/// is removed only when it is empty, so a file this guard did not create is never deleted.
#[derive(Debug)]
pub(crate) struct TempImage {
    dir: PathBuf,
    path: PathBuf,
}

impl TempImage {
    /// A new `.png` file name in `dir` ([`picture_folder`] in use), created when missing.
    /// Nothing is written to the file.
    pub(crate) fn in_folder(dir: PathBuf) -> Result<Self, BackendError> {
        Self::with_extension(dir, "png")
    }

    /// As [`TempImage::in_folder`], for a file with `extension`.
    pub(crate) fn with_extension(dir: PathBuf, extension: &str) -> Result<Self, BackendError> {
        fs::create_dir_all(&dir)
            .map_err(|e| file_error("the temporary folder was not created", &e))?;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        for _ in 0..MAX_NAME_TRIES {
            let number = NEXT_NAME.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("view-{number}-{nanos}.{extension}"));
            match path.try_exists() {
                Ok(false) => return Ok(Self { dir, path }),
                Ok(true) => {}
                Err(e) => {
                    let _ = fs::remove_dir(&dir);
                    return Err(file_error("the temporary folder is not readable", &e));
                }
            }
        }
        let _ = fs::remove_dir(&dir);
        Err(BackendError::Failed {
            cause: "no unused name for the temporary file was found".to_owned(),
        })
    }

    /// The file's path, for Solid Edge only.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The file's bytes, at most `max` of them, checked to start with [`PNG_SIGNATURE`].
    pub(crate) fn read_png(&self, max: u64) -> Result<Vec<u8>, BackendError> {
        let file = fs::File::open(&self.path)
            .map_err(|e| file_error("Solid Edge saved no picture file", &e))?;
        let mut bytes = Vec::new();
        let read = file.take(max.saturating_add(1)).read_to_end(&mut bytes);
        read.map_err(|e| file_error("the picture file was not readable", &e))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
            return Err(BackendError::Failed {
                cause: format!("the picture Solid Edge saved is larger than {max} bytes"),
            });
        }
        if !bytes.starts_with(&PNG_SIGNATURE) {
            return Err(BackendError::Failed {
                cause: "the picture Solid Edge saved is not a PNG file".to_owned(),
            });
        }
        Ok(bytes)
    }
}

impl Drop for TempImage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    /// A fresh folder of one test (not created yet), inside a scratch folder whose guard
    /// removes whatever a failed test leaves.
    fn folder(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(&format!("view-test-{name}"));
        let dir = scratch.path().join("pictures");
        (scratch, dir)
    }

    fn png(len: usize) -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.resize(len, 7);
        bytes
    }

    #[test]
    fn view_names_are_the_ones_solid_edge_takes() {
        let all = [
            NamedView::Iso,
            NamedView::Dimetric,
            NamedView::Trimetric,
            NamedView::Top,
            NamedView::Front,
            NamedView::Right,
        ];
        let names: Vec<&str> = all.iter().map(|v| v.name()).collect();
        assert_eq!(names, ["iso", "dimetric", "trimetric", "top", "front", "right"]);
        assert_eq!(NamedView::default(), NamedView::Iso);
    }

    #[test]
    fn each_file_name_is_new_and_in_the_folder() {
        let (_scratch, dir) = folder("names");
        let first = TempImage::in_folder(dir.clone()).unwrap();
        let second = TempImage::in_folder(dir.clone()).unwrap();
        assert_ne!(first.path(), second.path());
        for image in [&first, &second] {
            assert_eq!(image.path().parent(), Some(dir.as_path()));
            assert!(!image.path().exists());
            assert_eq!(image.path().extension().and_then(|e| e.to_str()), Some("png"));
        }
        drop((first, second));
        assert!(!dir.exists());
    }

    #[test]
    fn every_picture_gets_its_own_folder_under_the_temporary_folder() {
        let dir = picture_folder();
        assert_eq!(dir.parent(), Some(std::env::temp_dir().as_path()));
        let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(name.contains(&std::process::id().to_string()), "{name}");
        assert_ne!(dir, picture_folder());
    }

    #[test]
    fn a_png_is_read_back_and_deleted_with_its_folder() {
        let (_scratch, dir) = folder("read");
        let image = TempImage::in_folder(dir.clone()).unwrap();
        fs::write(image.path(), png(100)).unwrap();
        assert_eq!(image.read_png(100).unwrap(), png(100));
        let path = image.path().to_path_buf();
        drop(image);
        assert!(!path.exists());
        assert!(!dir.exists());
    }

    #[test]
    fn a_missing_file_a_large_file_and_another_format_are_refused_and_deleted() {
        let (_scratch, dir) = folder("refused");
        let missing = TempImage::in_folder(dir.clone()).unwrap();
        let e = missing.read_png(100).unwrap_err().to_string();
        assert!(e.contains("saved no picture file"), "{e}");
        drop(missing);

        let large = TempImage::in_folder(dir.clone()).unwrap();
        fs::write(large.path(), png(101)).unwrap();
        let e = large.read_png(100).unwrap_err().to_string();
        assert!(e.contains("larger than 100 bytes"), "{e}");
        drop(large);

        let bitmap = TempImage::in_folder(dir.clone()).unwrap();
        fs::write(bitmap.path(), b"BM not a png").unwrap();
        let e = bitmap.read_png(100).unwrap_err().to_string();
        assert!(e.contains("not a PNG file"), "{e}");
        let text = bitmap.path().to_str().unwrap().to_owned();
        assert!(!e.contains(&text), "the path stays out of the error: {e}");
        drop(bitmap);
        assert!(!dir.exists());
    }

    #[test]
    fn a_file_the_guard_did_not_create_keeps_the_folder() {
        let (_scratch, dir) = folder("shared");
        let image = TempImage::in_folder(dir.clone()).unwrap();
        let other = dir.join("other.txt");
        fs::write(&other, b"kept").unwrap();
        fs::write(image.path(), png(20)).unwrap();
        drop(image);
        assert!(other.exists());
    }
}
