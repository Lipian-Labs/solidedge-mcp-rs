// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drawing` against the scripted double of the modeling tests (no Solid Edge), wrapped so
//! that `SaveAsImage` and `SaveCopyAs` write files: the sheet and its background, the four
//! views added, scaled and moved, the dimensions counted, the picture read back, the PDF
//! written only to a new path, the draft cap, the note after a failure, and every handle but
//! the registered part's released. Names and numbers are invented.

use std::fs;
use std::path::PathBuf;

use se_com::automation::{AutomationError, Handle, Target, Value};

use super::drawing;
use super::output::png_size;
use crate::backend::com::modeling::tests::fake::{Fake, refused, timeout};
use crate::backend::com::modeling::{Registry, part_new, run};
use crate::backend::com::{Automation, Reader};
use crate::backend::drawing::{
    Background, DRAFT_LEFT_OPEN, DrawingDone, DrawingSpec, MAX_DRAFTS, SheetSize, ViewKind,
};
use crate::backend::modeling::DocId;
use crate::backend::view::PNG_SIGNATURE;
use crate::backend::{BackendError, DialogInfo, ErrorKind};

/// Metres per inch.
const IN: f64 = 0.0254;
/// What every view's frame reaches beyond its geometry.
const MARGIN: f64 = crate::backend::drawing::layout::VIEW_MARGIN_M;
/// The size of the picture Solid Edge saves.
const PICTURE: (u32, u32) = (2560, 944);

/// A member that fails: its object, its name, the error, and the kind reported.
type Failure = (&'static str, &'static str, fn() -> AutomationError, ErrorKind);

/// The double, writing the picture and the PDF where Solid Edge would.
struct Painter {
    fake: Fake,
    png: Vec<u8>,
    writes_pdf: bool,
    /// A file another program writes while Solid Edge saves the copy.
    meanwhile: Option<PathBuf>,
}

impl Automation for Painter {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.fake.get(target, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        let answer = self.fake.call(target, name, args)?;
        if let (Some(other), "SaveCopyAs") = (&self.meanwhile, name) {
            fs::write(other, b"theirs").unwrap();
        }
        if let Some(Value::Str(path)) = args.first() {
            match name {
                "SaveAsImage" => fs::write(path, &self.png).unwrap(),
                "SaveCopyAs" if self.writes_pdf => fs::write(path, b"%PDF invented").unwrap(),
                _ => {}
            }
        }
        Ok(answer)
    }

    fn put(&self, target: Target, name: &str, value: Value) -> Result<(), AutomationError> {
        self.fake.put(target, name, value)
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        self.fake.release(handle)
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }
}

/// A PNG file's start: the signature and a header chunk of [`PICTURE`]'s size.
fn png() -> Vec<u8> {
    let mut bytes = PNG_SIGNATURE.to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&PICTURE.0.to_be_bytes());
    bytes.extend_from_slice(&PICTURE.1.to_be_bytes());
    bytes.extend_from_slice(b"rest of an invented picture");
    bytes
}

/// A view's frame around geometry `width` x `height` (metres) centred on its origin.
fn frame(f: &mut Fake, view: &str, (width, height): (f64, f64)) {
    for (member, half) in [
        ("CropLeft", width / 2.0),
        ("CropRight", width / 2.0),
        ("CropTop", height / 2.0),
        ("CropBottom", height / 2.0),
    ] {
        f.val(view, member, Value::Float(half + MARGIN));
    }
    f.val(view, "SetOrigin", Value::Empty);
    f.val(view, "RetrieveDimensions", Value::Empty);
}

/// A Solid Edge with an ordered part (`part`, one model) and a draft template whose sheets
/// are `Sheet1`, `A-Sheet` and `B-Sheet`; the views of a 4 x 1 x 2 in block; each flat view's
/// retrieval adds dimensions (5, then 2, then 2).
fn solid_edge() -> Fake {
    let mut f = Fake::default();
    f.obj("app", "Documents", "docs");
    f.obj("docs", "Add(SolidEdge.PartDocument)", "part");
    f.val("part", "Name", Value::Str("Part1".to_owned()));
    f.val("part", "Type", Value::Int(1));
    f.val("part", "ModelingMode", Value::Int(2));
    f.val("part", "FullName", Value::Str("Part1".to_owned()));
    f.obj("part", "Models", "models");
    f.val("models", "Count", Value::Int(1));
    f.obj("docs", "Add(SolidEdge.DraftDocument)", "draft");
    f.val("draft", "Name", Value::Str("Draft1".to_owned()));
    f.obj("draft", "ActiveSheet", "sheet");
    f.obj("sheet", "SheetSetup", "setup");
    f.val("setup", "SheetWidth", Value::Float(0.4318));
    f.val("setup", "SheetHeight", Value::Float(0.2794));
    f.obj("draft", "Sheets", "sheets");
    f.val("sheets", "Count", Value::Int(3));
    for (index, sheet, name) in
        [("Item(1)", "s1", "Sheet1"), ("Item(2)", "s2", "A-Sheet"), ("Item(3)", "s3", "B-Sheet")]
    {
        f.obj("sheets", index, sheet);
        f.val(sheet, "Name", Value::Str(name.to_owned()));
    }
    f.obj("draft", "ModelLinks", "links");
    f.obj("links", "Add(Part1)", "link");
    f.obj("sheet", "DrawingViews", "views");
    f.obj("views", "AddPartView(link,4,1,0.1,0.1,0)", "front");
    f.obj("views", "AddByFold(front,1,0.1,0.2)", "top");
    f.obj("views", "AddByFold(front,3,0.2,0.1)", "right");
    f.obj("views", "AddPartView(link,9,1,0.2,0.2,0)", "iso");
    frame(&mut f, "front", (4.0 * IN, 2.0 * IN));
    frame(&mut f, "top", (4.0 * IN, IN));
    frame(&mut f, "right", (IN, 2.0 * IN));
    frame(&mut f, "iso", (0.09, 0.093));
    f.obj("sheet", "Dimensions", "dims");
    f.val("dims", "Count", Value::Int(0));
    for (view, total) in [("front", 5), ("top", 7), ("right", 9)] {
        f.effect((view, "RetrieveDimensions"), ("dims", "Count"), Value::Int(total));
    }
    f.obj("draft", "Windows", "windows");
    f.obj("windows", "Item(1)", "window");
    f.val("window", "Fit", Value::Empty);
    f.val("window", "SaveAsImage", Value::Empty);
    f.val("draft", "SaveCopyAs", Value::Empty);
    f
}

fn painter(fake: Fake) -> Painter {
    Painter { fake, png: png(), writes_pdf: true, meanwhile: None }
}

/// One call as the backend runs it; no release may be left for a later call.
fn step<T>(
    p: &Painter,
    registry: &mut Registry,
    act: impl FnOnce(&mut Reader<'_, Painter>, &mut Registry) -> Result<T, BackendError>,
) -> Result<T, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None);
    let result = run(p, &mut leftover, &mut item, registry, act);
    assert!(leftover.is_empty(), "releases refused: {leftover:?}");
    result
}

/// A registry holding the part as `doc-1`; the log starts empty.
fn registered(p: &Painter) -> Registry {
    let mut registry = Registry::default();
    step(p, &mut registry, part_new).unwrap();
    p.fake.clear_log();
    registry
}

fn spec() -> DrawingSpec {
    DrawingSpec {
        document: DocId(1),
        sheet: SheetSize::AnsiB,
        scale: None,
        dimensions: true,
        pdf: None,
    }
}

fn draw(p: &Painter, spec: &DrawingSpec) -> (Result<DrawingDone, BackendError>, Registry) {
    let mut registry = registered(p);
    let done = step(p, &mut registry, |r, g| drawing(r, g, spec));
    (done, registry)
}

fn has(p: &Painter, line: &str) -> bool {
    p.fake.log().iter().any(|l| l == line)
}

fn position(p: &Painter, start: &str) -> usize {
    let log = p.fake.log();
    log.iter().position(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{start}: {log:?}"))
}

/// A fresh folder of one test (created).
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("solidedge-mcp-com-drawing-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_drawing_sets_the_sheet_places_four_views_and_pictures_the_sheet() {
    let p = painter(solid_edge());
    let (done, registry) = draw(&p, &spec());
    let done = done.unwrap();
    assert_eq!(done.name.as_deref(), Some("Draft1"));
    assert_eq!(done.sheet_size, Some((0.4318, 0.2794)));
    assert_eq!(done.background, Background::Set("B-Sheet".to_owned()));
    for line in [
        "call docs.Add(SolidEdge.DraftDocument)",
        "put setup.SheetSizeOption=15",
        "put sheet.Background=s3",
        "call links.Add(Part1)",
        "put front.ScaleFactor=1",
        "put iso.ScaleFactor=0.5",
        "call window.Fit",
    ] {
        assert!(has(&p, line), "no {line:?} in {:?}", p.fake.log());
    }
    let kinds: Vec<ViewKind> = done.views.iter().map(|v| v.kind).collect();
    assert_eq!(kinds, [ViewKind::Front, ViewKind::Top, ViewKind::Right, ViewKind::Iso]);
    assert!(done.views.iter().all(|v| v.has_geometry), "{:?}", done.views);
    assert_eq!((done.placement.scale, done.placement.fits), (1.0, true));
    assert!(position(&p, "call front.SetOrigin(") < position(&p, "call top.SetOrigin("));
    assert!(position(&p, "put front.ScaleFactor") < position(&p, "call front.SetOrigin("));
    let dims = done.dimensions.unwrap();
    assert_eq!((dims.added, dims.refused.len()), (Some(9), 0));
    assert_eq!((done.image.width, done.image.height), PICTURE);
    assert_eq!(done.image.png, png());
    assert_eq!(done.pdf, None);
    assert!(!p.fake.log().iter().any(|l| l.contains("SaveCopyAs")));
    assert_eq!(registry.draft_count(), 1);
    assert_eq!(p.fake.live_names(), ["part"]);
}

#[test]
fn a_part_without_a_body_is_refused_before_a_draft_is_added() {
    let mut fake = solid_edge();
    fake.val("models", "Count", Value::Int(0));
    let p = painter(fake);
    let (done, registry) = draw(&p, &spec());
    let e = done.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert!(e.to_string().contains("a body to draw in doc-1"), "{e}");
    assert!(!has(&p, "call docs.Add(SolidEdge.DraftDocument)"), "{:?}", p.fake.log());
    assert_eq!(registry.draft_count(), 0);
}

#[test]
fn the_draft_cap_refuses_before_documents_add() {
    let p = painter(solid_edge());
    let mut registry = registered(&p);
    for _ in 0..MAX_DRAFTS {
        step(&p, &mut registry, |r, g| drawing(r, g, &spec())).unwrap();
    }
    p.fake.clear_log();
    let e = step(&p, &mut registry, |r, g| drawing(r, g, &spec())).unwrap_err();
    assert!(e.to_string().contains("already added 6 drafts"), "{e}");
    assert!(p.fake.log().is_empty(), "{:?}", p.fake.log());
    assert_eq!(registry.draft_count(), MAX_DRAFTS);
}

#[test]
fn an_add_that_times_out_counts_since_the_draft_may_still_come() {
    for (error, counted) in [(timeout as fn() -> AutomationError, 1), (refused, 0)] {
        let mut fake = solid_edge();
        fake.fail("docs", "Add(SolidEdge.DraftDocument)", error);
        let p = painter(fake);
        let (done, registry) = draw(&p, &spec());
        done.unwrap_err();
        assert_eq!(registry.draft_count(), counted);
    }
}

#[test]
fn a_failure_after_the_draft_was_added_says_it_is_still_open() {
    let cases: [Failure; 2] = [
        ("views", "AddByFold(front,3,0.2,0.1)", refused, ErrorKind::Failed),
        ("window", "Fit", timeout, ErrorKind::Timeout),
    ];
    for (object, member, error, kind) in cases {
        let mut fake = solid_edge();
        fake.fail(object, member, error);
        let p = painter(fake);
        let (done, registry) = draw(&p, &spec());
        let e = done.unwrap_err();
        assert_eq!(e.kind(), kind, "{e}");
        assert!(e.to_string().contains(DRAFT_LEFT_OPEN), "{e}");
        assert_eq!(registry.draft_count(), 1);
        assert_eq!(p.fake.live_names(), ["part"]);
    }
}

#[test]
fn a_missing_or_refused_background_keeps_the_template() {
    let p = painter(solid_edge());
    let asked = DrawingSpec { sheet: SheetSize::AnsiD, ..spec() };
    let done = draw(&p, &asked).0.unwrap();
    assert_eq!(done.background, Background::Missing("D-Sheet".to_owned()));
    assert!(has(&p, "put setup.SheetSizeOption=19"));
    assert!(!p.fake.log().iter().any(|l| l.starts_with("put sheet.Background")));

    let mut fake = solid_edge();
    fake.refuse_put("sheet", "Background");
    let p = painter(fake);
    let done = draw(&p, &spec()).0.unwrap();
    let Background::Refused { name, .. } = &done.background else { panic!("{done:?}") };
    assert_eq!(name, "B-Sheet");
    assert_eq!(p.fake.live_names(), ["part"]);
}

#[test]
fn dimensions_are_retrieved_only_when_asked_and_a_refusal_is_kept_per_view() {
    let p = painter(solid_edge());
    let done = draw(&p, &DrawingSpec { dimensions: false, ..spec() }).0.unwrap();
    assert_eq!(done.dimensions, None);
    assert!(!p.fake.log().iter().any(|l| l.contains("RetrieveDimensions")));

    let mut fake = solid_edge();
    fake.fail("top", "RetrieveDimensions", refused);
    let p = painter(fake);
    let dims = draw(&p, &spec()).0.unwrap().dimensions.unwrap();
    assert_eq!(dims.refused.len(), 1, "{dims:?}");
    assert_eq!(dims.refused[0].0, ViewKind::Top);
    assert!(has(&p, "call right.RetrieveDimensions"));
    assert!(!has(&p, "call iso.RetrieveDimensions"));
}

#[test]
fn a_pdf_is_written_to_a_new_path_and_an_existing_file_is_never_touched() {
    let dir = folder("pdf");
    let p = painter(solid_edge());
    let new = dir.join("new.pdf");
    let done = draw(&p, &DrawingSpec { pdf: Some(new.clone()), ..spec() }).0.unwrap();
    assert_eq!(done.pdf.as_ref(), Some(&new));
    assert_eq!(fs::read(&new).unwrap(), b"%PDF invented");
    // Solid Edge got a file of the server's own, which is gone again.
    let sent = p.fake.log().into_iter().find(|l| l.contains("SaveCopyAs")).unwrap();
    assert!(!sent.contains("new.pdf"), "{sent}");
    let own = sent.trim_start_matches("call draft.SaveCopyAs(").trim_end_matches(')');
    assert!(own.ends_with(".pdf") && !PathBuf::from(own).exists(), "{sent}");

    let old = dir.join("old.pdf");
    fs::write(&old, b"kept").unwrap();
    let p = painter(solid_edge());
    let e = draw(&p, &DrawingSpec { pdf: Some(old.clone()), ..spec() }).0.unwrap_err();
    let text = e.to_string();
    assert!(text.contains("exists already") && text.contains(DRAFT_LEFT_OPEN), "{text}");
    assert!(!p.fake.log().iter().any(|l| l.contains("SaveCopyAs")), "{:?}", p.fake.log());
    assert_eq!(fs::read(&old).unwrap(), b"kept");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_that_appears_while_the_copy_is_saved_is_kept() {
    let dir = folder("meanwhile");
    let path = dir.join("new.pdf");
    let p = Painter { meanwhile: Some(path.clone()), ..painter(solid_edge()) };
    let e = draw(&p, &DrawingSpec { pdf: Some(path.clone()), ..spec() }).0.unwrap_err();
    assert!(e.to_string().contains("exists already"), "{e}");
    assert_eq!(fs::read(&path).unwrap(), b"theirs");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_frame_that_is_not_a_finite_number_is_never_used() {
    let mut fake = solid_edge();
    fake.val("top", "CropLeft", Value::Float(f64::NAN));
    let p = painter(fake);
    let e = draw(&p, &spec()).0.unwrap_err();
    assert!(e.to_string().contains("CropLeft"), "{e}");
    assert!(!p.fake.log().iter().any(|l| l.contains("SetOrigin")));
}

#[test]
fn a_copy_that_leaves_no_file_is_an_error() {
    let dir = folder("no-file");
    let p = Painter { writes_pdf: false, ..painter(solid_edge()) };
    let path = dir.join("lost.pdf");
    let e = draw(&p, &DrawingSpec { pdf: Some(path), ..spec() }).0.unwrap_err();
    assert!(e.to_string().contains("wrote no PDF file"), "{e}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_picture_that_is_not_a_png_fails() {
    let p = Painter { png: b"GIF89a invented".to_vec(), ..painter(solid_edge()) };
    let e = draw(&p, &spec()).0.unwrap_err();
    assert!(e.to_string().contains("not a PNG file"), "{e}");
    assert_eq!(p.fake.live_names(), ["part"]);
}

#[test]
fn the_png_header_gives_the_size() {
    assert_eq!(png_size(&png()), Some(PICTURE));
    assert_eq!(png_size(&PNG_SIGNATURE), None);
    let mut other = png();
    other[12] = b'X';
    assert_eq!(png_size(&other), None);
}
