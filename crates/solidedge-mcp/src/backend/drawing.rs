// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_drawing` (offered only in `full` mode) and the checks that need no
//! Solid Edge.
//!
//! `se_drawing` adds a new draft document with four views of a part the session created
//! (`doc-N`): front, top and right in third angle, and an isometric view. It picks the sheet
//! size and its border, places the views with [`layout`], retrieves the model's dimensions
//! into the three flat views when asked, returns a PNG picture of the sheet and, when asked,
//! writes a PDF copy. The draft is never saved or closed by this server, and no handle of it
//! is kept: the session only counts the drafts it added ([`MAX_DRAFTS`]).
//!
//! # The PDF file
//!
//! Solid Edge opens a modal "overwrite?" dialog when the file already exists, and the call then
//! hangs. So [`check_pdf_path`] refuses, before anything is sent, every path that is not an
//! absolute path on a drive letter ending in `.pdf` in a folder that exists, every device or
//! UNC style path, every reserved device name, and every file that exists already;
//! [`pdf_still_free`] checks again right before the copy is written. Nothing is ever
//! overwritten or deleted.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind as IoKind;
use std::path::{Component, Path, PathBuf, Prefix};

use super::BackendError;
use super::modeling::DocId;
use super::view::ViewImage;

pub use self::layout::{Crops, Extents, Placement, Request, Room, ViewBox, plan};

/// The most drafts one session adds.
pub const MAX_DRAFTS: usize = 6;
/// The ProgID `Documents.Add` gets for a draft document.
pub const DRAFT_PROG_ID: &str = "SolidEdge.DraftDocument";
/// The smallest scale taken (paper over model).
pub const MIN_SCALE: f64 = 0.001;
/// The largest scale taken.
pub const MAX_SCALE: f64 = 100.0;
/// The longest PDF path taken, in bytes.
pub const MAX_PDF_PATH_BYTES: usize = 1024;

/// The standard scales of the ANSI sheets, smallest first.
pub const ANSI_SCALES: [f64; 9] = [0.031_25, 0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
/// The standard scales of the ISO sheets, smallest first.
pub const ISO_SCALES: [f64; 9] = [0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0];

/// Device names Windows reserves in every folder, compared without case and extension.
const RESERVED_NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
/// Characters a Windows file name cannot hold (`:` only after the drive letter).
const BAD_CHARS: [char; 7] = ['<', '>', '"', '|', '?', '*', ':'];

/// A sheet size and orientation (`SheetSetup.SheetSizeOption`), all wide (landscape).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SheetSize {
    /// ANSI A, 11 x 8.5 in.
    AnsiA,
    /// ANSI B, 17 x 11 in, the default.
    #[default]
    AnsiB,
    /// ANSI C, 22 x 17 in.
    AnsiC,
    /// ANSI D, 34 x 22 in.
    AnsiD,
    /// ISO A4, 297 x 210 mm.
    IsoA4,
    /// ISO A3, 420 x 297 mm.
    IsoA3,
    /// ISO A2, 594 x 420 mm.
    IsoA2,
    /// ISO A1, 841 x 594 mm.
    IsoA1,
}

impl SheetSize {
    /// Every size, in the order the tool lists them.
    pub const ALL: [Self; 8] = [
        Self::AnsiA,
        Self::AnsiB,
        Self::AnsiC,
        Self::AnsiD,
        Self::IsoA4,
        Self::IsoA3,
        Self::IsoA2,
        Self::IsoA1,
    ];

    /// The `SheetSizeOption` number of the wide sheet (measured for ANSI on Solid Edge 2026;
    /// the ISO numbers are the enumeration's).
    #[must_use]
    pub fn option(self) -> i64 {
        match self {
            Self::AnsiA => 13,
            Self::AnsiB => 15,
            Self::AnsiC => 17,
            Self::AnsiD => 19,
            Self::IsoA4 => 29,
            Self::IsoA3 => 31,
            Self::IsoA2 => 33,
            Self::IsoA1 => 35,
        }
    }

    /// `A`, `B`, `C`, `D`, `A4`, `A3`, `A2` or `A1`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::AnsiA => "A",
            Self::AnsiB => "B",
            Self::AnsiC => "C",
            Self::AnsiD => "D",
            Self::IsoA4 => "A4",
            Self::IsoA3 => "A3",
            Self::IsoA2 => "A2",
            Self::IsoA1 => "A1",
        }
    }

    /// Whether it is an ISO size.
    #[must_use]
    pub fn is_iso(self) -> bool {
        matches!(self, Self::IsoA4 | Self::IsoA3 | Self::IsoA2 | Self::IsoA1)
    }

    /// `ANSI B` or `ISO A3`.
    #[must_use]
    pub fn name(self) -> String {
        let standard = if self.is_iso() { "ISO" } else { "ANSI" };
        format!("{standard} {}", self.label())
    }

    /// The width and height in metres, wide.
    #[must_use]
    pub fn nominal(self) -> (f64, f64) {
        match self {
            Self::AnsiA => (0.2794, 0.2159),
            Self::AnsiB => (0.4318, 0.2794),
            Self::AnsiC => (0.5588, 0.4318),
            Self::AnsiD => (0.8636, 0.5588),
            Self::IsoA4 => (0.297, 0.210),
            Self::IsoA3 => (0.420, 0.297),
            Self::IsoA2 => (0.594, 0.420),
            Self::IsoA1 => (0.841, 0.594),
        }
    }

    /// The text the name of its background sheet holds, `B-Sheet`.
    #[must_use]
    pub fn background(self) -> String {
        format!("{}-Sheet", self.label())
    }

    /// The standard scales of its standard, smallest first.
    #[must_use]
    pub fn scales(self) -> &'static [f64] {
        if self.is_iso() { &ISO_SCALES } else { &ANSI_SCALES }
    }

    /// The size a label names, ignoring case and blanks around it.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        Self::ALL.into_iter().find(|s| s.label().eq_ignore_ascii_case(text))
    }
}

/// One of the four views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    /// The front view (`AddPartView`, `igFrontView`).
    Front,
    /// The top view, folded up from the front view.
    Top,
    /// The right view, folded right from the front view.
    Right,
    /// The isometric view (`AddPartView`, `igTopFrontRightView`).
    Iso,
}

impl ViewKind {
    /// `front`, `top`, `right` or `isometric`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Top => "top",
            Self::Right => "right",
            Self::Iso => "isometric",
        }
    }
}

/// What `se_drawing` asks for, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingSpec {
    /// A part document the modeling tools created.
    pub document: DocId,
    /// The sheet.
    pub sheet: SheetSize,
    /// The scale asked for (paper over model); `None` picks the largest standard one that fits.
    pub scale: Option<f64>,
    /// Whether the model's dimensions are retrieved into the front, top and right views.
    pub dimensions: bool,
    /// Where a PDF copy is written, checked by [`check_pdf_path`].
    pub pdf: Option<PathBuf>,
}

/// The border and title block (a background sheet) of the new sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Background {
    /// The background sheet of this name was set.
    Set(String),
    /// No background sheet's name holds the text asked for; the template's stays.
    Missing(String),
    /// Solid Edge refused to set the background sheet of this name; the template's stays.
    Refused {
        /// The background sheet's name.
        name: String,
        /// Solid Edge's answer.
        cause: String,
    },
}

/// One view as placed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewDone {
    /// Which view.
    pub kind: ViewKind,
    /// Its origin on the sheet, metres from the lower left corner.
    pub x: f64,
    /// See [`ViewDone::x`].
    pub y: f64,
    /// Its scale.
    pub scale: f64,
    /// Whether it shows any geometry (its frame is larger than the empty frame).
    pub has_geometry: bool,
}

/// The dimensions retrieved into the views.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DimensionsDone {
    /// How many the sheet gained, `None` when its count could not be read.
    pub added: Option<usize>,
    /// Views whose retrieval Solid Edge refused, with its answer.
    pub refused: Vec<(ViewKind, String)>,
}

/// A draft `se_drawing` added.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingDone {
    /// The draft's name, a title (it is never saved).
    pub name: Option<String>,
    /// The sheet size read back, metres; `None` when not answered.
    pub sheet_size: Option<(f64, f64)>,
    /// The border and title block.
    pub background: Background,
    /// The scales and where the views went.
    pub placement: Placement,
    /// The views, front, top, right, isometric.
    pub views: Vec<ViewDone>,
    /// The dimensions, `None` when not asked for.
    pub dimensions: Option<DimensionsDone>,
    /// The PDF copy written.
    pub pdf: Option<PathBuf>,
    /// The picture of the sheet.
    pub image: ViewImage,
}

/// The note every error after the draft was added carries (issue 64).
pub const DRAFT_LEFT_OPEN: &str = "a new draft document was added before this and is still \
                                   open in Solid Edge, unsaved; this server never saves or \
                                   closes it";

/// A scale as given, checked.
///
/// # Errors
///
/// A sentence.
pub fn check_scale(value: f64) -> Result<f64, String> {
    if !value.is_finite() || !(MIN_SCALE..=MAX_SCALE).contains(&value) {
        return Err(format!(
            "`scale` is {value}; give paper over model as a number from {MIN_SCALE} to \
             {MAX_SCALE}, e.g. 0.5 for 1:2."
        ));
    }
    Ok(value)
}

/// A scale in words: `1:2`, `2:1`, `1:1`, or the number when it is no whole ratio.
#[must_use]
pub fn scale_label(scale: f64) -> String {
    let whole = |v: f64| (v - v.round()).abs() < 1e-9 && v.round() >= 1.0;
    if whole(scale) {
        format!("{}:1", scale.round())
    } else if scale > 0.0 && whole(scale.recip()) {
        format!("1:{}", scale.recip().round())
    } else {
        format!("{scale}")
    }
}

/// The path of a PDF copy, checked: see the module notes.
///
/// # Errors
///
/// A sentence naming what is wrong; the path is quoted only through the caller.
pub fn check_pdf_path(text: &str) -> Result<PathBuf, String> {
    if text.len() > MAX_PDF_PATH_BYTES {
        return Err(format!("`pdf` is longer than {MAX_PDF_PATH_BYTES} bytes; shorten it."));
    }
    let path = Path::new(text);
    check_pdf_shape(path)?;
    match path.parent() {
        Some(parent) if parent.is_dir() => {}
        _ => return Err("`pdf`'s folder does not exist; give a folder that exists.".to_owned()),
    }
    free(path)?;
    Ok(path.to_path_buf())
}

/// The shape of the path: a drive letter, a root, plain names, a `.pdf` file name.
fn check_pdf_shape(path: &Path) -> Result<(), String> {
    let mut parts = path.components();
    let drive = matches!(
        parts.next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))
    );
    if !drive || parts.next() != Some(Component::RootDir) {
        return Err("`pdf` must be an absolute path on a drive, like C:\\Drawings\\part.pdf (no \
                    relative, UNC or device path)."
            .to_owned());
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return Err("`pdf` must not hold `.` or `..` parts.".to_owned());
        };
        check_name(name)?;
    }
    let is_pdf =
        path.extension().and_then(OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    let has_stem = path.file_stem().is_some_and(|s| !s.is_empty());
    if !is_pdf || !has_stem {
        return Err("`pdf` must name a file ending in .pdf.".to_owned());
    }
    Ok(())
}

/// One name of the path: no odd characters, no reserved device name, no trailing dot or blank.
fn check_name(name: &OsStr) -> Result<(), String> {
    let Some(name) = name.to_str() else {
        return Err("`pdf` is not valid Unicode.".to_owned());
    };
    if name.chars().any(|c| c.is_control() || BAD_CHARS.contains(&c)) {
        return Err("`pdf` holds a character a file name cannot hold (< > \" | ? * : or a \
                    control character)."
            .to_owned());
    }
    if name.ends_with(['.', ' ']) {
        return Err("A name in `pdf` ends in a dot or a blank; Windows drops those.".to_owned());
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let numbered = |prefix: &str| {
        stem.len() == 4
            && stem.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            && stem.chars().next_back().is_some_and(|c| c.is_ascii_digit())
    };
    let reserved = RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(stem));
    if reserved || numbered("COM") || numbered("LPT") {
        return Err(format!("`pdf` uses the reserved device name {stem}; choose another name."));
    }
    Ok(())
}

/// Whether nothing is at `path` (a dangling link counts as something), or the sentence why not.
fn free(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err("The PDF file exists already; this server never overwrites a file, so give \
                      a new file name."
            .to_owned()),
        Err(e) if e.kind() == IoKind::NotFound => Ok(()),
        Err(e) => Err(format!("Whether the PDF file exists could not be told ({}).", e.kind())),
    }
}

/// The check of [`check_pdf_path`] again, right before the copy is written: the file must
/// still not exist.
///
/// # Errors
///
/// [`BackendError::Failed`] when it exists or cannot be told.
pub fn pdf_still_free(path: &Path) -> Result<(), BackendError> {
    free(path).map_err(|cause| BackendError::Failed {
        cause: format!("the PDF was not written: {}", cause.trim_end_matches('.')),
    })
}

pub mod layout;

#[cfg(test)]
mod tests;
