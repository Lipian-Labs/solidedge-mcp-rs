// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drawing`'s arguments, checks and text (offered only in `full` mode). Everything here
//! runs without Solid Edge: the server checks the arguments with [`prepare_drawing`] (a dry run
//! stops after it, and so does a PDF path that exists already), asks the backend for the draft
//! and returns [`drawing_text`] with the picture as an image block.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

use super::modeling::{document_id, dry_run_text};
use super::{MAX_NAME_CHARS, MAX_PATH_CHARS, safe_text};
use crate::backend::drawing::{
    Background, DimensionsDone, DrawingDone, DrawingSpec, MAX_PDF_PATH_BYTES, SheetSize, ViewDone,
    ViewKind, check_pdf_path, check_scale, scale_label,
};
use crate::backend::modeling::Registered;

/// Inches per metre.
const INCHES_PER_M: f64 = 1.0 / 0.0254;
/// Bytes per kilobyte, for the picture's size.
const BYTES_PER_KB: f64 = 1024.0;

/// A sheet size, wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
pub enum SheetArg {
    /// ANSI A, 11 x 8.5 in.
    #[serde(rename = "A", alias = "a")]
    A,
    /// ANSI B, 17 x 11 in (the default).
    #[serde(rename = "B", alias = "b")]
    B,
    /// ANSI C, 22 x 17 in.
    #[serde(rename = "C", alias = "c")]
    C,
    /// ANSI D, 34 x 22 in.
    #[serde(rename = "D", alias = "d")]
    D,
    /// ISO A4, 297 x 210 mm.
    #[serde(rename = "A4", alias = "a4")]
    A4,
    /// ISO A3, 420 x 297 mm.
    #[serde(rename = "A3", alias = "a3")]
    A3,
    /// ISO A2, 594 x 420 mm.
    #[serde(rename = "A2", alias = "a2")]
    A2,
    /// ISO A1, 841 x 594 mm.
    #[serde(rename = "A1", alias = "a1")]
    A1,
}

impl SheetArg {
    fn sheet(self) -> SheetSize {
        match self {
            Self::A => SheetSize::AnsiA,
            Self::B => SheetSize::AnsiB,
            Self::C => SheetSize::AnsiC,
            Self::D => SheetSize::AnsiD,
            Self::A4 => SheetSize::IsoA4,
            Self::A3 => SheetSize::IsoA3,
            Self::A2 => SheetSize::IsoA2,
            Self::A1 => SheetSize::IsoA1,
        }
    }
}

/// Input of `se_drawing`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DrawingArgs {
    /// The document id se_part_new returned, e.g. "doc-1"; the part must have a body.
    #[schemars(length(max = 32))]
    pub document: String,
    /// The sheet, wide: ANSI "A", "B" (default), "C" or "D", or ISO "A4", "A3", "A2" or "A1".
    pub sheet: Option<SheetArg>,
    /// The scale, paper over model: 0.5 is 1:2, 2 is 2:1. By default the largest standard
    /// scale at which the views fit.
    pub scale: Option<f64>,
    /// Retrieve the model's dimensions into the front, top and right views (default true).
    pub dimensions: Option<bool>,
    /// Also write a PDF copy here: an absolute path ending in .pdf, in a folder that exists,
    /// to a file that does not exist yet (nothing is ever overwritten).
    #[schemars(length(max = 1024))]
    pub pdf: Option<String>,
    /// Check only; send nothing.
    pub dry_run: Option<bool>,
}

/// The longest `document` read, in bytes.
const MAX_DOCUMENT_BYTES: usize = 64;

/// `se_drawing`'s checks: a part this session created, the scale, and the PDF path (which
/// must not exist yet).
///
/// # Errors
///
/// The text of an error result.
pub fn prepare_drawing(args: &DrawingArgs, registered: &Registered) -> Result<DrawingSpec, String> {
    // Before any trimming, so padding does not get past the caps.
    if args.document.len() > MAX_DOCUMENT_BYTES {
        return Err(format!("`document` is longer than {MAX_DOCUMENT_BYTES} bytes."));
    }
    if args.pdf.as_ref().is_some_and(|p| p.len() > MAX_PDF_PATH_BYTES) {
        return Err(format!("`pdf` is longer than {MAX_PDF_PATH_BYTES} bytes; shorten it."));
    }
    let document = document_id(&args.document, registered)?;
    let sheet = args.sheet.map_or(SheetSize::AnsiB, SheetArg::sheet);
    let scale = args.scale.map(check_scale).transpose()?;
    let pdf = match args.pdf.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(text) => Some(check_pdf_path(text).map_err(|e| {
            format!("{e} (`pdf` was \"{}\"; nothing was sent.)", safe_text(text, MAX_PATH_CHARS))
        })?),
        None => None,
    };
    let dimensions = args.dimensions.unwrap_or(true);
    Ok(DrawingSpec { document, sheet, scale, dimensions, pdf })
}

/// The text of a dry run.
#[must_use]
pub fn drawing_dry_run(spec: &DrawingSpec) -> String {
    let scale = spec.scale.map_or_else(
        || "the largest standard scale that fits".to_owned(),
        |s| format!("scale {}", scale_label(s)),
    );
    let dims = if spec.dimensions { ", with the model's dimensions" } else { "" };
    let pdf = spec
        .pdf
        .as_ref()
        .map(|p| format!(", and a PDF copy written to {}", shown_path(p)))
        .unwrap_or_default();
    dry_run_text(&format!(
        "a new draft of {} would be added on an {} sheet at {scale}, with front, top, right and \
         isometric views{dims}{pdf}.",
        spec.document,
        spec.sheet.name()
    ))
}

fn shown_path(path: &std::path::Path) -> String {
    safe_text(&path.display().to_string(), MAX_PATH_CHARS)
}

/// `se_drawing`'s text; the picture follows it as an image block.
#[must_use]
pub fn drawing_text(spec: &DrawingSpec, done: &DrawingDone) -> String {
    let name = done
        .name
        .as_deref()
        .map_or_else(|| "(name unknown)".to_owned(), |n| format!("\"{}\"", safe_text(n, 260)));
    let mut out =
        format!("Added a new draft document {name} with the views of {}.\n", spec.document);
    sheet_lines(&mut out, spec, done);
    scale_line(&mut out, spec, done);
    out.push_str("Views (origin on the sheet, metres from its lower left corner):\n");
    for view in &done.views {
        view_line(&mut out, view, done);
    }
    dimension_lines(&mut out, done.dimensions.as_ref());
    if let Some(path) = &done.pdf {
        let path = shown_path(path);
        let _ = writeln!(out, "PDF: written to {path} (the draft itself stays unsaved).");
    }
    let kb = f64::from(u32::try_from(done.image.png.len()).unwrap_or(u32::MAX)) / BYTES_PER_KB;
    let _ = writeln!(
        out,
        "Picture: a {} x {} PNG of the sheet's views and dimensions ({kb:.0} KB; the border is \
         not in it) follows.",
        done.image.width, done.image.height
    );
    out.push_str(
        "The draft is open in Solid Edge and unsaved; this server never saves or closes it.\n",
    );
    out
}

fn sheet_lines(out: &mut String, spec: &DrawingSpec, done: &DrawingDone) {
    let size = match done.sheet_size {
        Some((w, h)) => {
            format!("{w:.4} x {h:.4} m ({:.2} x {:.2} in)", w * INCHES_PER_M, h * INCHES_PER_M)
        }
        None => {
            let (w, h) = spec.sheet.nominal();
            format!("size not read back; the nominal {w:.4} x {h:.4} m was used for the layout")
        }
    };
    let _ = writeln!(out, "Sheet: {}, {size}.", spec.sheet.name());
    let border = match &done.background {
        Background::Set(name) => {
            format!("background sheet \"{}\"", safe_text(name, MAX_NAME_CHARS))
        }
        Background::Missing(wanted) => format!(
            "no background sheet named \"{wanted}\" was found, so the template's border stays \
             (it may be drawn for another size)"
        ),
        Background::Refused { name, cause } => format!(
            "Solid Edge refused background sheet \"{}\" ({}), so the template's border stays \
             (it may be drawn for another size)",
            safe_text(name, MAX_NAME_CHARS),
            safe_text(cause, 300)
        ),
    };
    let _ = writeln!(out, "Border and title block: {border}.");
}

fn scale_line(out: &mut String, spec: &DrawingSpec, done: &DrawingDone) {
    let p = &done.placement;
    let scale = scale_label(p.scale);
    let best = p.best.map(scale_label);
    let line = match (spec.scale, p.fits, best) {
        (None, true, _) => format!("{scale}, the largest standard scale at which the views fit"),
        (Some(_), true, _) => format!("{scale}, as asked; the views fit"),
        (Some(_), false, Some(best)) => format!(
            "{scale}, as asked, but the views do NOT fit: they reach past the border or into the \
             title block or revision table. The largest standard scale that fits is {best}; \
             call again with that scale or a larger sheet"
        ),
        (_, false, _) => format!(
            "{scale}, but the views do NOT fit at any standard scale of this sheet: they reach \
             past the border or into the title block or revision table. Use a larger sheet"
        ),
    };
    let _ = writeln!(out, "Scale: {line}.");
}

fn view_line(out: &mut String, view: &ViewDone, done: &DrawingDone) {
    let geometry = if view.has_geometry {
        "has geometry"
    } else {
        "shows NO geometry (check the part in se_view)"
    };
    let mut line = format!(
        "- {} view at ({:.4}, {:.4}), scale {}, {geometry}",
        view.kind.label(),
        view.x,
        view.y,
        scale_label(view.scale)
    );
    if view.kind == ViewKind::Iso && !done.placement.iso_fits {
        line.push_str("; it does not fit its space at the upper right at any standard scale");
    }
    let _ = writeln!(out, "{line}");
}

fn dimension_lines(out: &mut String, dimensions: Option<&DimensionsDone>) {
    let Some(dims) = dimensions else {
        out.push_str("Dimensions: not asked for.\n");
        return;
    };
    match dims.added {
        Some(n) => {
            let _ = writeln!(
                out,
                "Dimensions: {n} retrieved from the model into the front, top and right views."
            );
        }
        None => out.push_str(
            "Dimensions: asked for in the front, top and right views; how many came is unknown \
             (the sheet's count was not answered).\n",
        ),
    }
    for (kind, cause) in &dims.refused {
        let _ = writeln!(
            out,
            "- Solid Edge refused the {} view's dimensions: {}",
            kind.label(),
            safe_text(cause, 300)
        );
    }
}

#[cfg(test)]
mod tests;
