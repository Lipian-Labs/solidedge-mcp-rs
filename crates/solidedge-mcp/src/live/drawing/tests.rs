// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drawing`'s argument checks and texts, on invented results.

use std::fs;
use std::path::PathBuf;

use super::*;
use crate::backend::drawing::{Placement, ViewKind};
use crate::backend::modeling::DocId;
use crate::backend::view::ViewImage;
use crate::scratch::Scratch;

fn reg() -> Registered {
    Registered { documents: vec![DocId(1), DocId(2)], ..Registered::default() }
}

fn args(json: &str) -> DrawingArgs {
    serde_json::from_str(json).unwrap()
}

/// A fresh folder of one test (created) and its path; the guard removes it when dropped.
fn folder(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(&format!("live-drawing-test-{name}"));
    let dir = scratch.path().to_path_buf();
    (scratch, dir)
}

fn placement(fits: bool, best: Option<f64>) -> Placement {
    Placement {
        scale: 1.0,
        fits,
        best,
        iso_scale: 0.5,
        iso_fits: true,
        front: (0.1108, 0.1204),
        top: (0.1108, 0.1935),
        right: (0.2093, 0.1204),
        iso: (0.3, 0.2),
    }
}

fn view(kind: ViewKind, x: f64, y: f64) -> ViewDone {
    let scale = if kind == ViewKind::Iso { 0.5 } else { 1.0 };
    ViewDone { kind, x, y, scale, has_geometry: true }
}

fn done() -> DrawingDone {
    DrawingDone {
        name: Some("Draft1".to_owned()),
        sheet_size: Some((0.4318, 0.2794)),
        background: Background::Set("B-Sheet".to_owned()),
        placement: placement(true, Some(1.0)),
        views: vec![
            view(ViewKind::Front, 0.1108, 0.1204),
            view(ViewKind::Top, 0.1108, 0.1935),
            view(ViewKind::Right, 0.2093, 0.1204),
            view(ViewKind::Iso, 0.3, 0.2),
        ],
        dimensions: Some(DimensionsDone { added: Some(9), refused: Vec::new() }),
        pdf: None,
        image: ViewImage { png: vec![0; 2048], width: 2560, height: 944 },
    }
}

fn spec() -> DrawingSpec {
    prepare_drawing(&args(r#"{"document": "doc-1"}"#), &reg()).unwrap()
}

#[test]
fn the_defaults_are_sheet_b_the_best_scale_and_dimensions() {
    let spec = spec();
    assert_eq!(
        spec,
        DrawingSpec {
            document: DocId(1),
            sheet: SheetSize::AnsiB,
            scale: None,
            dimensions: true,
            pdf: None,
        }
    );
}

#[test]
fn sheets_scales_and_dimensions_are_taken() {
    let given = args(r#"{"document": "doc-2", "sheet": "a3", "scale": 0.2, "dimensions": false}"#);
    let spec = prepare_drawing(&given, &reg()).unwrap();
    assert_eq!((spec.document, spec.sheet), (DocId(2), SheetSize::IsoA3));
    assert_eq!((spec.scale, spec.dimensions), (Some(0.2), false));
    assert_eq!(args(r#"{"document": "doc-1", "sheet": "D"}"#).sheet, Some(SheetArg::D));
    let bad = serde_json::from_str::<DrawingArgs>(r#"{"document": "doc-1", "sheet": "A0"}"#);
    assert!(bad.is_err());
}

#[test]
fn unknown_documents_bad_scales_and_bad_pdf_paths_are_refused() {
    let e = prepare_drawing(&args(r#"{"document": "doc-7"}"#), &reg()).unwrap_err();
    assert!(e.contains("No document doc-7"), "{e}");
    let e = prepare_drawing(&args(r#"{"document": "doc-1", "scale": 0}"#), &reg()).unwrap_err();
    assert!(e.contains("give paper over model"), "{e}");
    let e = prepare_drawing(&args(r#"{"document": "doc-1", "pdf": "out.pdf"}"#), &reg());
    let e = e.unwrap_err();
    assert!(e.contains("absolute path") && e.contains("nothing was sent"), "{e}");
}

#[test]
fn an_existing_pdf_is_refused_and_a_new_one_taken() {
    let (_scratch, dir) = folder("pdf");
    fs::write(dir.join("old.pdf"), b"kept").unwrap();
    let text = dir.to_str().unwrap().replace('\\', "\\\\");
    let old = format!(r#"{{"document": "doc-1", "pdf": "{text}\\old.pdf"}}"#);
    let e = prepare_drawing(&args(&old), &reg()).unwrap_err();
    assert!(e.contains("exists already"), "{e}");
    let new = format!(r#"{{"document": "doc-1", "pdf": " {text}\\new.pdf "}}"#);
    let spec = prepare_drawing(&args(&new), &reg()).unwrap();
    assert_eq!(spec.pdf, Some(dir.join("new.pdf")));
    let blank = prepare_drawing(&args(r#"{"document": "doc-1", "pdf": " "}"#), &reg()).unwrap();
    assert_eq!(blank.pdf, None);
}

#[test]
fn the_dry_run_says_what_would_be_added() {
    assert_eq!(
        drawing_dry_run(&spec()),
        "Dry run: a new draft of doc-1 would be added on an ANSI B sheet at the largest \
         standard scale that fits, with front, top, right and isometric views, with the \
         model's dimensions.\nNothing was sent to Solid Edge and nothing changed.\n"
    );
    let spec = DrawingSpec { scale: Some(0.5), dimensions: false, ..spec() };
    let text = drawing_dry_run(&spec);
    assert!(text.contains("at scale 1:2, with front") && text.contains("views."), "{text}");
}

#[test]
fn the_text_names_the_sheet_scale_views_dimensions_and_that_the_draft_stays_open() {
    let text = drawing_text(&spec(), &done());
    for expected in [
        "Added a new draft document \"Draft1\" with the views of doc-1.",
        "Sheet: ANSI B, 0.4318 x 0.2794 m (17.00 x 11.00 in).",
        "Border and title block: background sheet \"B-Sheet\".",
        "Scale: 1:1, the largest standard scale at which the views fit.",
        "- front view at (0.1108, 0.1204), scale 1:1, has geometry",
        "- isometric view at (0.3000, 0.2000), scale 1:2, has geometry",
        "Dimensions: 9 retrieved from the model into the front, top and right views.",
        "Picture: a 2560 x 944 PNG of the sheet's views and dimensions (2 KB;",
        "The draft is open in Solid Edge and unsaved; this server never saves or closes it.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("PDF"), "{text}");
}

#[test]
fn a_scale_that_does_not_fit_is_said_plainly_with_the_one_that_would() {
    let asked = DrawingSpec { scale: Some(4.0), ..spec() };
    let mut result = done();
    result.placement = Placement { scale: 4.0, ..placement(false, Some(1.0)) };
    let text = drawing_text(&asked, &result);
    assert!(text.contains("Scale: 4:1, as asked, but the views do NOT fit"), "{text}");
    assert!(text.contains("The largest standard scale that fits is 1:1"), "{text}");

    result.placement = Placement { scale: 0.031_25, ..placement(false, None) };
    let text = drawing_text(&spec(), &result);
    assert!(text.contains("do NOT fit at any standard scale of this sheet"), "{text}");
    assert!(text.contains("Use a larger sheet"), "{text}");
}

#[test]
fn borders_empty_views_unknown_counts_refusals_and_the_pdf_are_reported() {
    let mut result = done();
    result.sheet_size = None;
    result.background = Background::Missing("A4-Sheet".to_owned());
    result.views[1].has_geometry = false;
    result.placement.iso_fits = false;
    result.dimensions = Some(DimensionsDone {
        added: None,
        refused: vec![(ViewKind::Right, "refused".to_owned())],
    });
    result.pdf = Some(PathBuf::from("C:\\Drawings\\part.pdf"));
    let text = drawing_text(&spec(), &result);
    for expected in [
        "size not read back; the nominal 0.4318 x 0.2794 m was used",
        "no background sheet named \"A4-Sheet\" was found, so the template's border stays",
        "- top view at (0.1108, 0.1935), scale 1:1, shows NO geometry",
        "it does not fit its space at the upper right at any standard scale",
        "how many came is unknown",
        "- Solid Edge refused the right view's dimensions: refused",
        "PDF: written to C:\\Drawings\\part.pdf (the draft itself stays unsaved).",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    result.background = Background::Refused { name: "B-Sheet".to_owned(), cause: "no".into() };
    result.dimensions = None;
    let text = drawing_text(&spec(), &result);
    assert!(text.contains("Solid Edge refused background sheet \"B-Sheet\" (no)"), "{text}");
    assert!(text.contains("Dimensions: not asked for."), "{text}");
}
