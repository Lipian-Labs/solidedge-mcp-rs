// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the export backend call (`se_export`) against the Solid Edge running on this
//! machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_export_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document, extrudes a 40 x 30 x 20 mm
//! block in it, and exports it to every extension a part takes (`stp`, `step`, `x_t`, `igs`,
//! `stl`, `jt`, `pdf`, `dxf`) in a scratch folder of its own, checking each file's size and
//! first bytes and that the document kept its name and `Dirty`. Then it checks the refusals
//! before anything is sent: a target that exists (at the path check and again in the backend)
//! and a `dwg` for a part. It closes the part without saving at the end, and the scratch folder
//! is removed. Each COM call times out after 30 s (IGES takes about 7 s); on any error the test
//! stops at once without retrying (the part may then stay open; close it without saving). When
//! Solid Edge is not running it says so and passes.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::export::{FileCheck, MODEL_EXTENSIONS, Signature, check_export_path};
use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, DocId, DocumentKind, DocumentRefusal, Element,
    ErrorKind, ExportFormat, ExportSpec, ExtrudeSpec, Outcome, Point, Side, SketchSpec, Units,
};

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

const TIMEOUT: Duration = Duration::from_secs(30);
/// The block: half its length and width, and its height (millimetres).
const HALF_X: f64 = 20.0;
const HALF_Y: f64 = 15.0;
const HEIGHT: f64 = 20.0;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A point given in millimetres.
    pub(crate) fn mm(x: f64, y: f64) -> Point {
        let m = Units::Millimetre.metres();
        Point { x: x * m, y: y * m }
    }

    /// A rectangle from `(x1, y1)` to `(x2, y2)` (millimetres) as four lines.
    pub(crate) fn rectangle(x1: f64, y1: f64, x2: f64, y2: f64) -> Vec<Element> {
        let corners = [mm(x1, y1), mm(x2, y1), mm(x2, y2), mm(x1, y2)];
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

    /// The done answer of a document call; a refusal stops the test.
    pub(crate) fn done<T>(label: &str, outcome: Outcome<T>) -> T {
        outcome.unwrap_or_else(|refusal| panic!("{label} was refused: {refusal}"))
    }

    /// The 40 x 30 x 20 mm block on plane 1, extruded to its right.
    pub(crate) fn block(backend: &ComBackend, doc: DocId) {
        let outline = rectangle(-HALF_X, -HALF_Y, HALF_X, HALF_Y);
        let spec = SketchSpec::new(doc, 1, outline, None).unwrap();
        let sketched = timed("sketch (block)", || backend.sketch(&spec));
        let sketch = sketched.id.expect("the block's profile");
        let distance = HEIGHT * Units::Millimetre.metres();
        let spec =
            ExtrudeSpec { document: doc, sketch, extent: distance.into(), side: Side::Right };
        let extruded = timed("extrude (block)", || backend.extrude(&spec));
        assert!(extruded.volume.is_some_and(|v| v > 0.0), "{:?}", extruded.volume);
    }

    /// Export `doc` to the new file `name` (a full path) and check the file and the document.
    pub(crate) fn export(backend: &ComBackend, doc: DocId, name: &str) {
        let checked = check_export_path(name, DocumentKind::Part);
        let (path, format) = checked.unwrap_or_else(|e| panic!("{name}: {e}"));
        let spec = ExportSpec { document: doc, path, format };
        let label = format!("export ({format})");
        let exported = done(&label, timed(&label, || backend.document_export(&spec)));
        println!("  {:?}", exported.file);
        let FileCheck::Read(facts) = exported.file else { panic!("{name}: {:?}", exported.file) };
        assert!(facts.bytes > 0 && !facts.native, "{name}: {facts:?}");
        assert_ne!(facts.signature, Signature::Missing, "{name}: {facts:?}");
        assert!(exported.document_unchanged(), "{name}: {exported:?}");
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates a new part, exports it into a scratch folder \
            and closes it without saving"]
fn a_new_part_is_exported_to_every_format_a_part_takes_with_its_refusals() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    block(&backend, part.id);
    let scratch = scratch::Scratch::new("export-real");
    let folder = scratch.path().to_str().unwrap().to_owned();

    for extension in MODEL_EXTENSIONS {
        export(&backend, part.id, &format!("{folder}\\block.{extension}"));
    }

    // The refusals, before anything is sent: a target that exists, and a dwg for a part.
    let taken = format!("{folder}\\block.stp");
    let e = check_export_path(&taken, DocumentKind::Part).unwrap_err();
    assert!(e.contains("exists already"), "{e}");
    let onto = ExportSpec { document: part.id, path: taken, format: ExportFormat::Step };
    let refused = timed("export onto the file", || backend.document_export(&onto));
    assert!(matches!(refused, Err(DocumentRefusal::ExportTargetTaken(_))), "{refused:?}");
    let e = check_export_path(&format!("{folder}\\block.dwg"), DocumentKind::Part).unwrap_err();
    assert!(e.contains("exported only to"), "{e}");

    let discard = CloseSpec { document: part.id, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = done("close (discard)", closed);
    println!("  {closed:?}");
    assert!(closed.count_dropped(), "{closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
