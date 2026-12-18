// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_open`, `se_save` and `se_close` against the scripted object model of the modeling tests
//! (no Solid Edge): what is sent, what is refused before anything is sent, the checks after
//! each call, and the registry. Paths and names are invented; a scratch folder of its own holds
//! the files of a test that needs real ones.

use std::fs;

use se_com::automation::{AutomationError, Value};

use super::{close, open, save};
use crate::backend::com::modeling::tests::fake::Fake;
use crate::backend::com::modeling::{Registry, run};
use crate::backend::com::Reader;
use crate::backend::lifecycle::{CloseSpec, DocumentRefusal, OpenSpec, SaveSpec};
use crate::backend::modeling::DocId;
use crate::backend::{BackendError, DocumentKind, ErrorKind};
use crate::scratch::Scratch;

/// The file `se_open` opens in these tests.
const NEW_FILE: &str = r"C:\Work\new.par";
/// Its folder.
const NEW_FOLDER: &str = r"C:\Work";
/// The file of the document the user has open.
const USER_FILE: &str = r"C:\Work\theirs.asm";

/// The object behind a handle went away (its document closed).
fn object_gone() -> AutomationError {
    AutomationError::ObjectGone { member: "x".to_owned(), hresult: 0x8001_0108_u32 as i32 }
}

/// A Solid Edge with one document of the user's open, whose `Documents.Open` answers `doc`
/// for [`NEW_FILE`] and raises the count to two.
fn solid_edge() -> Fake {
    let mut f = Fake::default();
    f.obj("app", "Documents", "docs");
    f.val("docs", "Count", Value::Int(1));
    f.obj("app", "ActiveDocument", "theirs");
    f.obj("docs", "Item(1)", "theirs");
    let documents = [("theirs", "theirs.asm", USER_FILE), ("doc", "new.par", NEW_FILE)];
    for (object, name, full) in documents {
        f.val(object, "Name", Value::Str(name.to_owned()));
        f.val(object, "FullName", Value::Str(full.to_owned()));
        f.val(object, "Path", Value::Str(NEW_FOLDER.to_owned()));
        f.val(object, "Dirty", Value::Bool(false));
        f.val(object, "ReadOnly", Value::Bool(false));
    }
    f.val("theirs", "Type", Value::Int(3));
    f.val("doc", "Type", Value::Int(1));
    f.obj("docs", "Open", "doc");
    f.effect(("docs", "Open"), ("docs", "Count"), Value::Int(2));
    f
}

fn spec(path: &str) -> OpenSpec {
    OpenSpec { path: path.to_owned(), given: path.to_owned() }
}

/// One call as the backend runs it; no release may be left for a later call.
fn step<T>(
    fake: &Fake,
    registry: &mut Registry,
    act: impl FnOnce(&mut Reader<'_, Fake>, &mut Registry) -> Result<T, BackendError>,
) -> Result<T, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None);
    let result = run(fake, &mut leftover, &mut item, registry, act);
    assert!(leftover.is_empty(), "releases refused: {leftover:?}");
    result
}

/// A registry holding [`NEW_FILE`] as `doc-1`; the log starts empty.
fn opened(fake: &Fake) -> Registry {
    let mut registry = Registry::default();
    let done = step(fake, &mut registry, |r, g| open(r, g, &spec(NEW_FILE))).unwrap().unwrap();
    assert_eq!(done.id, DocId(1));
    fake.clear_log();
    registry
}

/// Whether anything that could change a document was sent: every call and put could.
fn sent(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|l| l.starts_with("call ") || l.starts_with("put ")).collect()
}

#[test]
fn a_new_file_is_opened_with_one_argument_and_registered_with_its_kind() {
    let fake = solid_edge();
    let mut registry = Registry::default();
    let done = step(&fake, &mut registry, |r, g| open(r, g, &spec(NEW_FILE))).unwrap().unwrap();
    assert_eq!((done.id, done.kind, done.read_only), (DocId(1), DocumentKind::Part, Some(false)));
    assert_eq!((done.full_path.as_str(), done.already), (NEW_FILE, false));
    assert_eq!(sent(&fake), [format!("call docs.Open({NEW_FILE})")]);
    assert_eq!(registry.view().opened, [(DocId(1), DocumentKind::Part)]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_file_the_user_has_open_is_refused_before_anything_is_sent() {
    let fake = solid_edge();
    let mut registry = Registry::default();
    let theirs = spec(&USER_FILE.to_uppercase());
    let done = step(&fake, &mut registry, |r, g| open(r, g, &theirs)).unwrap();
    assert_eq!(done, Err(DocumentRefusal::OpenElsewhere));
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
    assert!(registry.view().documents.is_empty());
    assert!(fake.live_names().is_empty());
}

#[test]
fn a_file_this_session_opened_answers_its_id_and_is_not_opened_again() {
    let fake = solid_edge();
    let mut registry = opened(&fake);
    let done = step(&fake, &mut registry, |r, g| open(r, g, &spec(NEW_FILE))).unwrap().unwrap();
    assert_eq!((done.id, done.already), (DocId(1), true));
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
}

#[test]
fn a_list_without_every_path_is_refused() {
    let mut fake = solid_edge();
    fake.unset("theirs", "FullName");
    let mut registry = Registry::default();
    let done = step(&fake, &mut registry, |r, g| open(r, g, &spec(NEW_FILE))).unwrap();
    assert_eq!(done, Err(DocumentRefusal::PartialList { total: 1, read: 0 }));
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
}

#[test]
fn a_document_that_is_not_the_new_one_is_not_registered() {
    let mut fake = solid_edge();
    fake.no_effects_on("docs");
    let mut registry = Registry::default();
    let err = step(&fake, &mut registry, |r, g| open(r, g, &spec(NEW_FILE))).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert!(cause.contains("went from 1 to 1") && cause.contains("not registered"), "{cause}");
    assert!(registry.view().documents.is_empty());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}

#[test]
fn a_registered_document_the_user_closed_is_not_found_and_dropped() {
    let mut fake = solid_edge();
    let mut registry = opened(&fake);
    fake.fail("doc", "Name", object_gone);
    let asked = SaveSpec { document: DocId(1), target: None };
    let err = step(&fake, &mut registry, |r, g| save(r, g, &asked)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("closed in Solid Edge"), "{err}");
    assert!(registry.view().documents.is_empty());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}

#[test]
fn a_document_never_saved_or_read_only_is_not_saved() {
    for (member, value, refusal) in [
        ("Path", Value::Str(String::new()), DocumentRefusal::NeverSaved),
        ("ReadOnly", Value::Bool(true), DocumentRefusal::ReadOnly { known: true }),
    ] {
        let mut fake = solid_edge();
        let mut registry = opened(&fake);
        fake.val("doc", member, value);
        let asked = SaveSpec { document: DocId(1), target: None };
        let done = step(&fake, &mut registry, |r, g| save(r, g, &asked)).unwrap();
        assert_eq!(done, Err(refusal));
        assert!(sent(&fake).is_empty(), "{member}: {:?}", fake.log());
    }
}

#[test]
fn a_save_is_verified_by_dirty_full_name_and_the_file() {
    let scratch = Scratch::new("lifecycle-com-save");
    let dir = scratch.path().to_str().unwrap().to_owned();
    let file = format!("{dir}\\kept.par");
    fs::write(&file, b"invented").unwrap();
    let mut fake = solid_edge();
    let mut registry = opened(&fake);
    for (member, text) in [("FullName", file.as_str()), ("Path", dir.as_str())] {
        fake.val("doc", member, Value::Str(text.to_owned()));
    }
    fake.val("doc", "Dirty", Value::Bool(true));
    fake.effect(("doc", "Save"), ("doc", "Dirty"), Value::Bool(false));
    fake.val("doc", "Save", Value::Empty);
    let asked = SaveSpec { document: DocId(1), target: None };
    let done = step(&fake, &mut registry, |r, g| save(r, g, &asked)).unwrap().unwrap();
    assert_eq!(sent(&fake), ["call doc.Save"]);
    assert_eq!((done.dirty, done.file_bytes, done.saved_as), (Some(false), Some(8), false));
    assert!(done.verified(), "{done:?}");
}

#[test]
fn save_as_sends_the_new_path_and_refuses_a_file_that_appeared_meanwhile() {
    let scratch = Scratch::new("lifecycle-com-save-as");
    let target = format!("{}\\copy.par", scratch.path().to_str().unwrap());
    let mut fake = solid_edge();
    let mut registry = opened(&fake);
    fake.val("doc", "SaveAs", Value::Empty);
    fake.effect(("doc", "SaveAs"), ("doc", "FullName"), Value::Str(target.clone()));
    let asked = SaveSpec { document: DocId(1), target: Some(target.clone()) };
    let done = step(&fake, &mut registry, |r, g| save(r, g, &asked)).unwrap().unwrap();
    assert_eq!(sent(&fake), [format!("call doc.SaveAs({target})")]);
    assert!(done.saved_as && done.path_matches(), "{done:?}");
    assert_eq!(done.file_bytes, None, "the stand-in writes no file");
    fake.clear_log();
    fs::write(&target, b"kept").unwrap();
    let done = step(&fake, &mut registry, |r, g| save(r, g, &asked)).unwrap();
    assert!(matches!(done, Err(DocumentRefusal::TargetTaken(_))), "{done:?}");
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
    assert_eq!(fs::read(&target).unwrap(), b"kept");
}

#[test]
fn a_changed_document_is_closed_only_with_discard() {
    let mut fake = solid_edge();
    let mut registry = opened(&fake);
    fake.val("doc", "Dirty", Value::Bool(true));
    let keep = CloseSpec { document: DocId(1), discard: false };
    let done = step(&fake, &mut registry, |r, g| close(r, g, &keep)).unwrap();
    assert_eq!(done, Err(DocumentRefusal::Unsaved { known: true }));
    assert!(sent(&fake).is_empty(), "{:?}", fake.log());
    assert_eq!(registry.view().documents, [DocId(1)]);
}

#[test]
fn closing_sends_close_false_drops_the_document_and_counts_one_less() {
    let mut fake = solid_edge();
    let mut registry = opened(&fake);
    fake.val("doc", "Dirty", Value::Bool(true));
    fake.val("doc", "Close", Value::Empty);
    fake.effect(("doc", "Close"), ("docs", "Count"), Value::Int(1));
    let discard = CloseSpec { document: DocId(1), discard: true };
    let done = step(&fake, &mut registry, |r, g| close(r, g, &discard)).unwrap().unwrap();
    assert_eq!(sent(&fake), ["call doc.Close(false)"]);
    let counts = (done.had_changes, done.count_before, done.count_after);
    assert_eq!(counts, (Some(true), Some(2), Some(1)));
    assert!(done.count_dropped());
    assert!(registry.view().documents.is_empty());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}
