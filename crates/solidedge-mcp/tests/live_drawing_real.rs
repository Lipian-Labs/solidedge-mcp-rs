// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the drawing backend call (`se_drawing`) against the Solid Edge running on
//! this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_drawing_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document with a 4 x 2 x 1 in block,
//! then one new draft of it on an ANSI B sheet with the model's dimensions, and writes a PDF
//! copy and the picture to new files under the target folder's scratch area. It checks that
//! every view has geometry, that the views fit at the scale picked, that dimensions were
//! retrieved and that the PDF file exists. It leaves the new part and the new draft open in
//! Solid Edge, unsaved; close both without saving. Each COM call times out after 30 s; on any
//! error the test stops at once without retrying. When Solid Edge is not running it says so
//! and passes.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use solidedge_mcp::backend::{
    Backend, BackendError, Background, ComBackend, DrawingSpec, Element, ErrorKind, ExtrudeSpec,
    Point, SheetSize, Side, SketchSpec, Units,
};

const TIMEOUT: Duration = Duration::from_secs(30);

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A point given in inches.
    pub(crate) fn inch(x: f64, y: f64) -> Point {
        let m = Units::Inch.metres();
        Point { x: x * m, y: y * m }
    }

    /// A rectangle from `(x1, y1)` to `(x2, y2)` (inches) as four lines.
    pub(crate) fn rectangle(x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<Element> {
        let corners = [inch(x1, y1), inch(x2, y1), inch(x2, y2), inch(x1, y2)];
        let next = corners.iter().cycle().skip(1);
        corners.iter().zip(next).map(|(&start, &end)| Element::Line { start, end }).collect()
    }

    /// The answer of one backend call; any error stops the test at once.
    pub(crate) fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> T {
        let started = Instant::now();
        let result = call();
        let took = started.elapsed();
        match result {
            Ok(value) => {
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                value
            }
            Err(e) => panic!(
                "{label} failed after {} ms ({:?}: {e}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    /// A new folder for this run's files under the target folder's scratch area. It stays on
    /// purpose: the tester looks at the picture and the PDF.
    pub(crate) fn run_folder() -> PathBuf {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("drawing-{stamp}"));
        fs::create_dir_all(env!("CARGO_TARGET_TMPDIR")).unwrap();
        fs::create_dir(&dir).unwrap();
        dir
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates a new part and a new draft and leaves them open"]
fn a_block_gets_a_drawing_with_four_views_dimensions_a_picture_and_a_pdf() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let doc = part.id;
    let spec = SketchSpec::new(doc, 1, rectangle(-2.0, -1.0, 2.0, 1.0), None).unwrap();
    let done = timed("sketch (block)", || backend.sketch(&spec));
    let sketch = done.id.unwrap_or_else(|| panic!("Profile.End answered {}", done.status));
    let distance = Units::Inch.metres();
    let spec = ExtrudeSpec { document: doc, sketch, extent: distance.into(), side: Side::Right };
    timed("extrude (block)", || backend.extrude(&spec));

    let dir = run_folder();
    let pdf = dir.join("block.pdf");
    let spec = DrawingSpec {
        document: doc,
        sheet: SheetSize::AnsiB,
        scale: None,
        dimensions: true,
        pdf: Some(pdf.clone()),
    };
    let done = timed("drawing", || backend.drawing(&spec));
    println!("  draft {:?}, sheet {:?}", done.name, done.sheet_size);
    println!("  background {:?}", done.background);
    println!("  placement {:?}", done.placement);
    for view in &done.views {
        println!("  {view:?}");
    }
    println!("  dimensions {:?}", done.dimensions);
    let picture = dir.join("sheet.png");
    fs::write(&picture, &done.image.png).unwrap();
    println!("  picture {} x {} in {}", done.image.width, done.image.height, picture.display());
    println!("  PDF {}", pdf.display());

    assert!(!matches!(done.background, Background::Refused { .. }), "{:?}", done.background);
    assert_eq!(done.views.len(), 4);
    assert!(done.views.iter().all(|v| v.has_geometry), "{:?}", done.views);
    assert!(done.placement.fits && done.placement.iso_fits, "{:?}", done.placement);
    let dims = done.dimensions.expect("dimensions were asked for");
    assert!(dims.added.is_some_and(|n| n > 0), "{dims:?}");
    assert!(pdf.exists());
    // Kept by the registry: the part document and the block's profile; nothing of the draft.
    assert_eq!(backend.live_handles().unwrap(), Some(2));
}
