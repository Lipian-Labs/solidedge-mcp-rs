// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_export` against the scripted object model of the modeling tests (no Solid Edge): the
//! one-argument `SaveCopyAs`, the target checked free again right before it, the re-read of
//! the document, the file check, and the timeout note. The scripted model writes no file, so
//! the file check finds none unless a test writes one. Paths and names are invented; a scratch
//! folder of each test holds its files.

use std::fs;

use se_com::automation::{AutomationError, Target, Value};

use super::export;
use crate::backend::com::Act;
use crate::backend::com::modeling::tests::fake::{Fake, timeout};
use crate::backend::com::modeling::{Registry, run};
use crate::backend::export::{DocState, ExportFormat, ExportSpec, Exported, FileCheck};
use crate::backend::lifecycle::{DocumentRefusal, Outcome};
use crate::backend::modeling::DocId;
use crate::backend::{BackendError, DocumentKind, ErrorKind};
use crate::scratch::Scratch;

/// The document's file, as Solid Edge reports it.
const OWN_FILE: &str = r"C:\Work\block.par";

/// The object behind a handle went away (its document closed).
fn object_gone() -> AutomationError {
    AutomationError::ObjectGone { member: "x".to_owned(), hresult: 0x8001_0108_u32 as i32 }
}

/// A Solid Edge with one saved, changed part, registered as doc-1; the log starts empty.
fn solid_edge() -> (Fake, Registry) {
    let mut f = Fake::default();
    f.val("doc", "Name", Value::Str("block.par".to_owned()));
    f.val("doc", "FullName", Value::Str(OWN_FILE.to_owned()));
    f.val("doc", "Path", Value::Str(r"C:\Work".to_owned()));
    f.val("doc", "Dirty", Value::Bool(true));
    f.val("doc", "SaveCopyAs", Value::Empty);
    f.obj("app", "ActiveDocument", "doc");
    let mut registry = Registry::default();
    let (mut leftover, mut item) = (Vec::new(), None);
    let id = run(&f, &mut leftover, &mut item, &mut registry, |r, g| {
        let what = "Application.ActiveDocument";
        let answer = r.act(Act::Get, Target::Root, "ActiveDocument", &[], what)?;
        let Some(doc) = answer.as_handle() else { panic!("not an object") };
        r.keep(doc);
        Ok(g.add_opened(doc, DocumentKind::Part))
    });
    assert_eq!(id.unwrap(), DocId(1));
    f.clear_log();
    (f, registry)
}

/// An export of doc-1 to `file` in `scratch`.
fn spec(scratch: &Scratch, file: &str, format: ExportFormat) -> ExportSpec {
    let path = scratch.path().join(file).to_str().unwrap().to_owned();
    ExportSpec { document: DocId(1), path, format }
}

/// One call as the backend runs it; no release may be left for a later call.
fn step(
    fake: &Fake,
    registry: &mut Registry,
    asked: &ExportSpec,
) -> Result<Outcome<Exported>, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None);
    let result = run(fake, &mut leftover, &mut item, registry, |r, g| export(r, g, asked));
    assert!(leftover.is_empty(), "releases refused: {leftover:?}");
    result
}

/// Every call and put sent: each could change something.
fn sent(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|l| l.starts_with("call ") || l.starts_with("put ")).collect()
}

#[test]
fn save_copy_as_gets_one_argument_and_the_document_is_read_before_and_after() {
    let scratch = Scratch::new("export-com-sent");
    let (fake, mut registry) = solid_edge();
    let asked = spec(&scratch, "block.stp", ExportFormat::Step);
    let done = step(&fake, &mut registry, &asked).unwrap().unwrap();
    assert_eq!(sent(&fake), [format!("call doc.SaveCopyAs({})", asked.path)]);
    let state = DocState { full_path: Some(OWN_FILE.to_owned()), dirty: Some(true) };
    assert_eq!((&done.before, &done.after), (&state, &state));
    assert!(done.document_unchanged());
    assert_eq!(done.file, FileCheck::Missing, "the scripted model writes no file");
    assert!(!done.verified());
    assert_eq!(fake.live_names(), ["doc"], "only the registered document stays");
}

#[test]
fn a_file_written_meanwhile_is_refused_before_the_call_and_kept() {
    let scratch = Scratch::new("export-com-taken");
    let (fake, mut registry) = solid_edge();
    let asked = spec(&scratch, "block.stp", ExportFormat::Step);
    fs::write(&asked.path, b"kept").unwrap();
    let done = step(&fake, &mut registry, &asked).unwrap();
    assert!(matches!(done, Err(DocumentRefusal::ExportTargetTaken(_))), "{done:?}");
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
    assert_eq!(fs::read(&asked.path).unwrap(), b"kept");
}

#[test]
fn a_document_renamed_or_saved_by_the_call_is_seen() {
    let scratch = Scratch::new("export-com-renamed");
    let (mut fake, mut registry) = solid_edge();
    let asked = spec(&scratch, "block.stp", ExportFormat::Step);
    fake.effect(("doc", "SaveCopyAs"), ("doc", "FullName"), Value::Str(asked.path.clone()));
    fake.effect(("doc", "SaveCopyAs"), ("doc", "Dirty"), Value::Bool(false));
    let done = step(&fake, &mut registry, &asked).unwrap().unwrap();
    assert_eq!(done.after.full_path.as_deref(), Some(asked.path.as_str()));
    assert_eq!(done.after.dirty, Some(false));
    assert!(!done.document_unchanged());
}

#[test]
fn a_registered_document_the_user_closed_is_not_found_and_nothing_is_sent() {
    let scratch = Scratch::new("export-com-gone");
    let (mut fake, mut registry) = solid_edge();
    fake.fail("doc", "Name", object_gone);
    let asked = spec(&scratch, "block.stp", ExportFormat::Step);
    let err = step(&fake, &mut registry, &asked).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
    assert!(registry.view().documents.is_empty());
}

#[test]
fn a_timeout_says_the_file_may_still_come_and_names_the_iges_time() {
    let scratch = Scratch::new("export-com-timeout");
    for (format, file, slow) in
        [(ExportFormat::Iges, "block.igs", true), (ExportFormat::Step, "block.stp", false)]
    {
        let (mut fake, mut registry) = solid_edge();
        fake.fail("doc", "SaveCopyAs", timeout);
        let asked = spec(&scratch, file, format);
        let err = step(&fake, &mut registry, &asked).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Timeout, "{format:?}");
        let text = err.to_string();
        assert!(text.contains("Solid Edge may still write the file"), "{text}");
        assert_eq!(text.contains("IGES takes about 7 s"), slow, "{text}");
    }
}
