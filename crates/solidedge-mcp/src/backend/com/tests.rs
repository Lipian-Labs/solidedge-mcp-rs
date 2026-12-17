// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM readers against a scripted [`Automation`] double whose objects are handles minted
//! with `Handle::from_str`, so every handle a reader obtains is counted and must be released by
//! the time the reader is gone. Then [`ComBackend`] itself on objects that are certainly not
//! running (no Solid Edge needed).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::Access;

use super::*;

const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;
const DISP_E_EXCEPTION: i32 = 0x8002_0009_u32 as i32;

#[derive(Clone)]
enum Answer {
    Val(Value),
    Obj(String),
    Fail(fn() -> AutomationError),
}

fn missing() -> AutomationError {
    AutomationError::MemberNotFound {
        member: "x".to_owned(),
        access: Access::Get,
        hresult: DISP_E_MEMBERNOTFOUND,
    }
}

fn exception() -> AutomationError {
    AutomationError::Exception {
        member: "x".to_owned(),
        source: None,
        description: None,
        code: 0,
        scode: DISP_E_EXCEPTION,
    }
}

fn timeout() -> AutomationError {
    AutomationError::Timeout { member: "x".to_owned(), waited: Duration::from_millis(250) }
}

fn not_running() -> AutomationError {
    AutomationError::NotRunning { prog_id: "SolidEdge.Application".to_owned() }
}

fn busy() -> AutomationError {
    AutomationError::Busy { member: "Name".to_owned(), running_for: Duration::from_millis(1500) }
}

/// A scripted object model: answers per (object, member), objects as minted handles.
#[derive(Default)]
struct Fake {
    answers: HashMap<(String, String), Answer>,
    refuse_item_get: bool,
    release_fails: Mutex<bool>,
    live: Mutex<HashMap<Handle, String>>,
    minted: Mutex<u32>,
    log: Mutex<Vec<String>>,
}

impl Fake {
    fn set(&mut self, object: &str, member: &str, answer: Answer) {
        self.answers.insert((object.to_owned(), member.to_owned()), answer);
    }

    fn live(&self) -> usize {
        self.live.lock().unwrap().len()
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn resolve(
        &self,
        kind: &str,
        target: Target,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        let object = match target {
            Target::Root => "app".to_owned(),
            Target::Object(h) => match self.live.lock().unwrap().get(&h) {
                Some(id) => id.clone(),
                None => return Err(AutomationError::StaleHandle { handle: h }),
            },
        };
        let member = match args {
            [] => name.to_owned(),
            [Value::Int(i)] => format!("{name}({i})"),
            other => panic!("unexpected arguments {other:?}"),
        };
        self.log.lock().unwrap().push(format!("{kind} {object}.{member}"));
        if kind == "get" && name == "Item" && self.refuse_item_get {
            return Err(missing());
        }
        match self.answers.get(&(object, member)) {
            None => Err(missing()),
            Some(Answer::Val(v)) => Ok(v.clone()),
            Some(Answer::Fail(f)) => Err(f()),
            Some(Answer::Obj(id)) => {
                let mut minted = self.minted.lock().unwrap();
                *minted = minted.wrapping_add(1);
                let handle: Handle = format!("obj-1-1-{}-1", *minted).parse().unwrap();
                self.live.lock().unwrap().insert(handle, id.clone());
                Ok(Value::Object(handle))
            }
        }
    }
}

impl Automation for Fake {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.resolve("get", target, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.resolve("call", target, name, args)
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        if *self.release_fails.lock().unwrap() {
            return Err(busy());
        }
        match self.live.lock().unwrap().remove(&handle) {
            Some(_) => Ok(()),
            None => Err(AutomationError::StaleHandle { handle }),
        }
    }
}

/// One document of the model: name, full path, type number, modified, read-only.
type Doc = (&'static str, &'static str, i64, bool, bool);

const DOCS: [Doc; 3] = [
    ("Widget.par", "C:\\Work\\Widget.par", 1, true, false),
    ("Frame.asm", "C:\\Work\\Frame.asm", 3, false, false),
    ("Plate.psm", "C:\\Work\\Plate.psm", 4, false, true),
];

/// A running Solid Edge with `docs` open and document `active` (0-based) active.
fn solid_edge(docs: &[Doc], active: Option<usize>) -> Fake {
    let mut fake = Fake::default();
    fake.set("app", "Name", Answer::Val(Value::Str("Solid Edge".to_owned())));
    fake.set("app", "Version", Answer::Val(Value::Str("1.2.3".to_owned())));
    fake.set("app", "Visible", Answer::Val(Value::Bool(true)));
    fake.set("app", "Documents", Answer::Obj("docs".to_owned()));
    fake.set("docs", "Count", Answer::Val(Value::Int(docs.len() as i64)));
    for (i, (name, full, kind, dirty, read_only)) in docs.iter().enumerate() {
        let id = format!("doc{i}");
        fake.set("docs", &format!("Item({})", i.wrapping_add(1)), Answer::Obj(id.clone()));
        fake.set(&id, "Name", Answer::Val(Value::Str((*name).to_owned())));
        fake.set(&id, "FullName", Answer::Val(Value::Str((*full).to_owned())));
        let folder = full.rsplit_once('\\').map_or("", |(folder, _)| folder);
        fake.set(&id, "Path", Answer::Val(Value::Str(folder.to_owned())));
        fake.set(&id, "Type", Answer::Val(Value::Int(*kind)));
        fake.set(&id, "Dirty", Answer::Val(Value::Bool(*dirty)));
        fake.set(&id, "ReadOnly", Answer::Val(Value::Bool(*read_only)));
    }
    match active {
        Some(i) => {
            fake.set("app", "ActiveDocument", Answer::Obj(format!("doc{i}")));
            fake.set("app", "ActiveDocumentType", Answer::Val(Value::Int(docs[i].2)));
        }
        None => fake.set("app", "ActiveDocument", Answer::Val(Value::Nothing)),
    }
    fake
}

/// Run `read` with a fresh reader on `fake`; returns the result and the leftover handles.
fn with_reader<T>(
    fake: &Fake,
    read: impl FnOnce(&mut Reader<'_, Fake>) -> Result<T, BackendError>,
) -> (Result<T, BackendError>, Vec<Handle>, Option<ItemAccess>) {
    let mut leftover = Vec::new();
    let mut item = None;
    let result = {
        let mut reader = Reader::new(fake, &mut leftover, &mut item);
        read(&mut reader)
    };
    (result, leftover, item)
}

fn doc(
    name: &str,
    kind: DocumentKind,
    modified: bool,
    read_only: bool,
    active: bool,
) -> DocumentInfo {
    DocumentInfo {
        name: Some(name.to_owned()),
        kind: Some(kind),
        modified: Some(modified),
        read_only: Some(read_only),
        active: Some(active),
        full_path: None,
    }
}

#[test]
fn status_reads_the_application_and_releases_everything() {
    let fake = solid_edge(&DOCS, Some(1));
    let (status, leftover, _) = with_reader(&fake, read_status);
    assert_eq!(
        status.unwrap(),
        AppStatus {
            name: Some("Solid Edge".to_owned()),
            version: Some("1.2.3".to_owned()),
            visible: Some(true),
            document_count: Some(3),
            active: ActiveDocument::Some {
                name: Some("Frame.asm".to_owned()),
                kind: Some(DocumentKind::Assembly)
            },
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    // Only property gets.
    assert!(fake.log().iter().all(|l| l.starts_with("get ")), "{:?}", fake.log());
}

#[test]
fn status_with_no_documents_reads_no_active_document() {
    let fake = solid_edge(&[], None);
    let (status, _, _) = with_reader(&fake, read_status);
    let status = status.unwrap();
    assert_eq!(status.document_count, Some(0));
    assert_eq!(status.active, ActiveDocument::None);
    assert!(!fake.log().iter().any(|l| l.contains("ActiveDocument")), "{:?}", fake.log());
    assert_eq!(fake.live(), 0);
}

#[test]
fn missing_members_are_unknown_not_errors() {
    let mut fake = solid_edge(&DOCS, Some(0));
    fake.answers.remove(&("app".to_owned(), "Version".to_owned()));
    fake.set("app", "Visible", Answer::Fail(exception));
    fake.set("app", "ActiveDocumentType", Answer::Fail(missing));
    // An object where a string was expected: unknown, and its handle released.
    fake.set("doc0", "Name", Answer::Obj("stray".to_owned()));
    fake.answers.remove(&("doc1".to_owned(), "Dirty".to_owned()));
    let (status, _, _) = with_reader(&fake, read_status);
    let status = status.unwrap();
    assert_eq!(status.version, None);
    assert_eq!(status.visible, None);
    assert_eq!(status.active, ActiveDocument::Some { name: None, kind: None });
    assert_eq!(fake.live(), 0);
    let (list, _, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: false }));
    let list = list.unwrap();
    assert_eq!(list.items[0].name, None);
    // The active document is told by its full path when the name is unknown.
    assert_eq!(list.items[0].active, Some(true));
    assert_eq!(list.items[1].modified, None);
    assert_eq!(list.items[1].kind, Some(DocumentKind::Assembly));
    assert_eq!(fake.live(), 0);
}

#[test]
fn documents_are_listed_with_the_active_one_and_cut_at_the_limit() {
    let fake = solid_edge(&DOCS, Some(2));
    let (list, leftover, item) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 200, with_paths: false }));
    assert_eq!(
        list.unwrap(),
        DocumentList {
            total: 3,
            items: vec![
                doc("Widget.par", DocumentKind::Part, true, false, false),
                doc("Frame.asm", DocumentKind::Assembly, false, false, false),
                doc("Plate.psm", DocumentKind::SheetMetal, false, true, true),
            ],
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert_eq!(item, Some(ItemAccess::PropertyGet));
    assert!(fake.log().iter().all(|l| l.starts_with("get ")), "{:?}", fake.log());

    fake.log.lock().unwrap().clear();
    let (list, _, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 2, with_paths: true }));
    let list = list.unwrap();
    assert_eq!(list.total, 3);
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.items[1].full_path.as_deref(), Some("C:\\Work\\Frame.asm"));
    assert!(!fake.log().iter().any(|l| l.contains("Item(3)")), "{:?}", fake.log());
    assert_eq!(fake.live(), 0);
}

#[test]
fn the_active_document_is_told_by_name_when_paths_are_empty() {
    // Never saved: `FullName` is the title, `Path` is empty.
    let docs: [Doc; 2] =
        [("Draft1", "Draft1", 2, true, false), ("Part1", "Part1", 1, false, false)];
    let fake = solid_edge(&docs, Some(1));
    let (list, _, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: true }));
    let list = list.unwrap();
    assert_eq!(list.items[0].active, Some(false));
    assert_eq!(list.items[1].active, Some(true));
    assert_eq!(list.items[1].full_path.as_deref(), Some(""));
}

#[test]
fn no_active_document_or_an_unanswered_one() {
    let mut fake = solid_edge(&DOCS, None);
    let (list, _, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: false }));
    assert!(list.unwrap().items.iter().all(|d| d.active == Some(false)));
    fake.set("app", "ActiveDocument", Answer::Fail(exception));
    let (list, _, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: false }));
    assert!(list.unwrap().items.iter().all(|d| d.active.is_none()));
    let (active, _, _) = with_reader(&fake, read_active_document);
    assert_eq!(active.unwrap_err().kind(), crate::backend::ErrorKind::Unsupported);
    assert_eq!(fake.live(), 0);
}

#[test]
fn item_falls_back_to_a_method_call_only_when_the_get_is_refused() {
    let mut fake = solid_edge(&DOCS, Some(0));
    fake.refuse_item_get = true;
    let (list, _, item) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: false }));
    assert_eq!(list.unwrap().items.len(), 3);
    assert_eq!(item, Some(ItemAccess::MethodCall));
    let items: Vec<String> = fake.log().into_iter().filter(|l| l.contains(".Item(")).collect();
    // One refused get, then method calls only.
    assert_eq!(
        items,
        ["get docs.Item(1)", "call docs.Item(1)", "call docs.Item(2)", "call docs.Item(3)"]
    );
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_timeout_midway_fails_the_call_and_still_releases_every_handle() {
    let mut fake = solid_edge(&DOCS, Some(0));
    fake.set("doc1", "Type", Answer::Fail(timeout));
    let (list, leftover, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: false }));
    assert_eq!(
        list.unwrap_err(),
        BackendError::Timeout {
            what: "Document.Type".to_owned(),
            waited: Duration::from_millis(250)
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert!(!fake.log().iter().any(|l| l.contains("Item(3)")), "stopped at the timeout");
}

#[test]
fn not_running_busy_and_disconnected_fail_the_call() {
    let mut fake = solid_edge(&DOCS, Some(0));
    fake.set("app", "Name", Answer::Fail(not_running));
    let (status, _, _) = with_reader(&fake, read_status);
    assert_eq!(status.unwrap_err().kind(), crate::backend::ErrorKind::NotRunning);
    fake.set("app", "Name", Answer::Fail(busy));
    let (status, _, _) = with_reader(&fake, read_status);
    assert_eq!(
        status.unwrap_err(),
        BackendError::Busy {
            detail: "an earlier call (Name) did not return and has been running for 1500 ms"
                .to_owned()
        }
    );
    fake.set("app", "Name", Answer::Val(Value::Str("Solid Edge".to_owned())));
    fake.set(
        "doc0",
        "Dirty",
        Answer::Fail(|| AutomationError::Disconnected {
            member: "Dirty".to_owned(),
            hresult: 0x8001_0108_u32 as i32,
        }),
    );
    let (list, _, _) =
        with_reader(&fake, |r| read_documents(r, ListOptions { limit: 10, with_paths: false }));
    assert_eq!(
        list.unwrap_err(),
        BackendError::Disconnected {
            detail: "while reading Document.Dirty, HRESULT 0x80010108".to_owned()
        }
    );
    assert_eq!(fake.live(), 0);
}

#[test]
fn releases_refused_while_busy_are_kept_and_done_by_the_next_call() {
    let fake = solid_edge(&DOCS, Some(0));
    *fake.release_fails.lock().unwrap() = true;
    let (status, mut leftover, _) = with_reader(&fake, read_status);
    assert!(status.is_ok());
    // Documents and ActiveDocument could not be released.
    assert_eq!(leftover.len(), 2);
    assert_eq!(fake.live(), 2);
    *fake.release_fails.lock().unwrap() = false;
    retry_releases(&fake, &mut leftover);
    assert!(leftover.is_empty());
    assert_eq!(fake.live(), 0);
}

#[test]
fn the_active_document_has_its_full_path() {
    let fake = solid_edge(&DOCS, Some(2));
    let (active, _, _) = with_reader(&fake, read_active_document);
    assert_eq!(
        active.unwrap(),
        Some(DocumentInfo {
            full_path: Some("C:\\Work\\Plate.psm".to_owned()),
            ..doc("Plate.psm", DocumentKind::SheetMetal, false, true, true)
        })
    );
    let none = solid_edge(&[], None);
    let (active, _, _) = with_reader(&none, read_active_document);
    assert_eq!(active.unwrap(), None);
    assert_eq!(fake.live(), 0);
    assert_eq!(none.live(), 0);
}

#[test]
fn com_backend_starts_nothing_until_called_and_reports_not_running() {
    // Registered on every Windows, but in-process: never in the running object table.
    let backend = ComBackend::with_prog_id("Scripting.Dictionary", Duration::from_secs(5));
    assert_eq!(backend.live_handles().unwrap(), None, "no session before the first call");
    let err = backend.status().unwrap_err();
    assert_eq!(
        err,
        BackendError::NotRunning { detail: "no running Solid Edge to attach to".to_owned() }
    );
    assert_eq!(
        backend.documents(ListOptions { limit: 5, with_paths: false }).unwrap_err().kind(),
        crate::backend::ErrorKind::NotRunning
    );
    assert_eq!(
        backend.active_document().unwrap_err().kind(),
        crate::backend::ErrorKind::NotRunning
    );
    assert_eq!(backend.live_handles().unwrap(), Some(0));
    assert_eq!(backend.item_access(), None);

    let backend = ComBackend::with_prog_id("SeMcpTest.Never.Registered", Duration::from_secs(5));
    assert_eq!(
        backend.status().unwrap_err(),
        BackendError::NotRunning {
            detail: "Solid Edge is not registered on this machine; is it installed?".to_owned()
        }
    );
    let backend = ComBackend::with_prog_id("bad prog id", Duration::from_secs(5));
    assert_eq!(backend.status().unwrap_err().kind(), crate::backend::ErrorKind::Failed);
}
