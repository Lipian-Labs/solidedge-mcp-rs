// SPDX-License-Identifier: MIT OR Apache-2.0
//! The selection and feature readers against a scripted [`Automation`] double whose objects
//! are minted handles, so every handle a reader obtains is counted and must be released by the
//! time the reader is gone: after a success, a timeout or busy refusal partway, a document of
//! the wrong kind and a replaced document. Names and numbers are invented, except the type,
//! status and mode numbers, which are the type libraries' (see `backend/selection.rs`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{Access, AutomationError, Handle, Target, Value};

use super::super::features::read_features;
use super::super::{Automation, ItemAccess, Reader};
use super::read_selection;
use crate::backend::features::{FeatureInfo, FeatureList, FeatureStatus, ModelingMode};
use crate::backend::properties::{DocumentHeader, DocumentRead, MAX_KEPT_CHARS, Page, Text};
use crate::backend::selection::{SelectedItem, Selection};
use crate::backend::{BackendError, DialogInfo, DocumentKind, DocumentRef, ErrorKind};

const EXTRUDED_PROTRUSION: i64 = 462_094_706;
const EXTRUDED_CUTOUT: i64 = 462_094_714;
const REFERENCE_PLANE: i64 = 732_824_896;
const SKETCH: i64 = 1_689_979_564;
const STATUS_OK: i64 = 1_216_476_310;
const STATUS_FAILED: i64 = 1_216_476_311;
const STATUS_SUPPRESSED: i64 = 1_216_476_313;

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
        hresult: 0x8002_0003_u32 as i32,
    }
}

fn timeout() -> AutomationError {
    AutomationError::Timeout { member: "x".to_owned(), waited: Duration::from_millis(250) }
}

fn object_gone() -> AutomationError {
    AutomationError::ObjectGone { member: "x".to_owned(), hresult: 0x8001_0108_u32 as i32 }
}

/// What an object that went away partway through a read reports as `what`.
fn went_away(what: &str) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "the object behind {what} went away (closed?) while it was read; read it again"
        ),
    }
}

fn server_busy() -> AutomationError {
    AutomationError::ServerBusy {
        member: "Name".to_owned(),
        waited: Duration::from_millis(900),
        hresult: 0x8001_010A_u32 as i32,
    }
}

/// A scripted object model: answers per (object, member with arguments), objects minted as
/// handles. The collections' `Item` answers only as a call; the documents' `Item` only as a
/// get (as `Documents.Item` is read first).
#[derive(Default)]
struct Fake {
    answers: HashMap<(String, String), Answer>,
    live: Mutex<HashMap<Handle, String>>,
    minted: Mutex<u32>,
    log: Mutex<Vec<String>>,
}

impl Fake {
    fn set(&mut self, object: &str, member: &str, answer: Answer) {
        self.answers.insert((object.to_owned(), member.to_owned()), answer);
    }

    fn str(&mut self, object: &str, member: &str, text: &str) {
        self.set(object, member, Answer::Val(Value::Str(text.to_owned())));
    }

    fn int(&mut self, object: &str, member: &str, n: i64) {
        self.set(object, member, Answer::Val(Value::Int(n)));
    }

    fn obj(&mut self, object: &str, member: &str, id: &str) {
        self.set(object, member, Answer::Obj(id.to_owned()));
    }

    fn unset(&mut self, object: &str, member: &str) {
        self.answers.remove(&(object.to_owned(), member.to_owned()));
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
        let method = name == "Item" && object != "docs";
        if method != (kind == "call") {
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
        match self.live.lock().unwrap().remove(&handle) {
            Some(_) => Ok(()),
            None => Err(AutomationError::StaleHandle { handle }),
        }
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }
}

/// Two open documents: a saved part (active) and a saved assembly. The part has three objects
/// selected (a face with no name, a reference plane, a protrusion) and a feature list of four
/// (a plane, a sketch, a protrusion, a suppressed cutout that failed).
fn model() -> Fake {
    let mut f = Fake::default();
    f.obj("app", "Documents", "docs");
    f.int("docs", "Count", 2);
    f.obj("docs", "Item(1)", "part");
    f.obj("docs", "Item(2)", "asm");
    f.obj("app", "ActiveDocument", "part");
    f.str("part", "Name", "Widget.par");
    f.str("part", "FullName", "C:\\Work\\Widget.par");
    f.str("part", "Path", "C:\\Work");
    f.int("part", "Type", 1);
    f.str("asm", "Name", "Frame.asm");
    f.str("asm", "FullName", "C:\\Work\\Frame.asm");
    f.str("asm", "Path", "C:\\Work");
    f.int("asm", "Type", 3);
    // The selection.
    f.obj("part", "SelectSet", "sel");
    f.int("sel", "Count", 3);
    f.obj("sel", "Item(1)", "face");
    f.int("face", "Type", 7);
    f.obj("sel", "Item(2)", "plane");
    f.int("plane", "Type", REFERENCE_PLANE);
    f.str("plane", "Name", "Front");
    f.obj("sel", "Item(3)", "f2");
    // The feature list.
    f.obj("part", "DesignEdgebarFeatures", "feats");
    f.int("feats", "Count", 4);
    for i in 0..4_usize {
        let n = i.checked_add(1).unwrap();
        f.obj("feats", &format!("Item({n})"), &format!("f{i}"));
    }
    f.str("f0", "Name", "Base");
    f.int("f0", "Type", REFERENCE_PLANE);
    f.str("f1", "Name", "Sketch 1");
    f.int("f1", "Type", SKETCH);
    f.str("f2", "Name", "Extrude 1");
    f.int("f2", "Type", EXTRUDED_PROTRUSION);
    f.int("f2", "Status", STATUS_OK);
    f.set("f2", "Suppress", Answer::Val(Value::Bool(false)));
    f.int("f2", "ModelingModeType", 2);
    f.str("f3", "Name", "Cut 1");
    f.int("f3", "Type", EXTRUDED_CUTOUT);
    f.int("f3", "Status", STATUS_SUPPRESSED);
    f.set("f3", "Suppress", Answer::Val(Value::Bool(true)));
    f.int("f3", "ModelingModeType", 2);
    f
}

fn with_reader<T>(
    fake: &Fake,
    read: impl FnOnce(&mut Reader<'_, Fake>) -> Result<T, BackendError>,
) -> (Result<T, BackendError>, Vec<Handle>) {
    let mut leftover = Vec::new();
    let mut item: Option<ItemAccess> = None;
    let result = {
        let mut reader = Reader::new(fake, &mut leftover, &mut item);
        read(&mut reader)
    };
    (result, leftover)
}

fn widget() -> DocumentHeader {
    DocumentHeader { name: Some("Widget.par".to_owned()), kind: Some(DocumentKind::Part) }
}

fn t(text: &str) -> Option<Text> {
    Some(Text::new(text))
}

const ALL: Page = Page { offset: 0, limit: 100 };

fn selected(position: usize, type_number: i64, name: Option<&str>) -> SelectedItem {
    SelectedItem { position, read: true, type_number: Some(type_number), name: name.and_then(t) }
}

fn feature(position: usize, name: &str, type_number: i64) -> FeatureInfo {
    FeatureInfo {
        position,
        read: true,
        name: t(name),
        type_number: Some(type_number),
        ..FeatureInfo::default()
    }
}

/// Every method call in the log: only collection `Item`s may be called.
fn calls(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|l| l.starts_with("call ")).collect()
}

#[test]
fn the_selection_is_read_with_types_and_names_and_every_handle_is_released() {
    let fake = model();
    let (read, leftover) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap(),
        DocumentRead::Read {
            document: widget(),
            data: Selection {
                total: 3,
                offset: 0,
                items: vec![
                    selected(0, 7, None),
                    selected(1, REFERENCE_PLANE, Some("Front")),
                    selected(2, EXTRUDED_PROTRUSION, Some("Extrude 1")),
                ],
                unreadable: 0,
            },
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert_eq!(calls(&fake), ["call sel.Item(1)", "call sel.Item(2)", "call sel.Item(3)"]);
}

#[test]
fn a_selection_window_reads_only_its_items_and_unreadable_ones_keep_their_place() {
    let mut fake = model();
    fake.set(
        "sel",
        "Item(2)",
        Answer::Fail(|| AutomationError::Exception {
            member: "Item".to_owned(),
            source: None,
            description: None,
            code: 0,
            scode: 0x8002_0009_u32 as i32,
        }),
    );
    let page = Page { offset: 1, limit: 1 };
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, page));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    // An all-unreadable window still has its row, at its position.
    assert_eq!(
        data,
        Selection {
            total: 3,
            offset: 1,
            items: vec![SelectedItem { position: 1, ..SelectedItem::default() }],
            unreadable: 1,
        }
    );
    assert_eq!(calls(&fake), ["call sel.Item(2)"]);
    // Not an object where one was expected: unreadable too, and released.
    fake.set("sel", "Item(3)", Answer::Val(Value::Int(4)));
    let page = Page { offset: 2, limit: 5 };
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, page));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!((data.items.len(), data.unreadable, data.items[0].read), (1, 1, false));
    // Past the end: only the count is read.
    fake.log.lock().unwrap().clear();
    let page = Page { offset: 9, limit: 5 };
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, page));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!((data.total, data.offset, data.items.len()), (3, 9, 0));
    assert!(calls(&fake).is_empty());
    assert_eq!(fake.live(), 0);
}

#[test]
fn an_empty_selection_and_long_names() {
    let mut fake = model();
    fake.int("sel", "Count", 0);
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(data, Selection::default());
    assert!(calls(&fake).is_empty());
    let mut fake = model();
    fake.str("plane", "Name", &"P".repeat(MAX_KEPT_CHARS + 3));
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    let name = data.items[1].name.clone().unwrap();
    assert_eq!((name.chars, name.text.chars().count()), (MAX_KEPT_CHARS + 3, MAX_KEPT_CHARS));
    assert_eq!(fake.live(), 0);
}

#[test]
fn the_feature_list_is_read_in_order_with_its_flags() {
    let fake = model();
    let (read, leftover) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap(),
        DocumentRead::Read {
            document: widget(),
            data: FeatureList {
                total: 4,
                offset: 0,
                items: vec![
                    feature(0, "Base", REFERENCE_PLANE),
                    feature(1, "Sketch 1", SKETCH),
                    FeatureInfo {
                        status: Some(FeatureStatus::Ok),
                        suppressed: Some(false),
                        mode: Some(ModelingMode::Ordered),
                        ..feature(2, "Extrude 1", EXTRUDED_PROTRUSION)
                    },
                    FeatureInfo {
                        status: Some(FeatureStatus::Suppressed),
                        suppressed: Some(true),
                        mode: Some(ModelingMode::Ordered),
                        ..feature(3, "Cut 1", EXTRUDED_CUTOUT)
                    },
                ],
                unreadable: 0,
            },
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert_eq!(
        calls(&fake),
        ["call feats.Item(1)", "call feats.Item(2)", "call feats.Item(3)", "call feats.Item(4)"]
    );
    // Only gets besides: the Status out-value is never passed.
    assert!(fake.log().contains(&"get f2.Status".to_owned()), "{:?}", fake.log());
}

#[test]
fn a_feature_window_keeps_positions_across_unreadable_entries() {
    let mut fake = model();
    fake.unset("feats", "Item(2)");
    fake.int("f2", "Status", STATUS_FAILED);
    let page = Page { offset: 1, limit: 2 };
    let (read, _) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, page));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(
        data.items.iter().map(|i| (i.position, i.read)).collect::<Vec<_>>(),
        [(1, false), (2, true)]
    );
    assert_eq!(data.items[1].status, Some(FeatureStatus::Failed));
    assert_eq!((data.total, data.offset, data.unreadable), (4, 1, 1));
    assert_eq!(calls(&fake), ["call feats.Item(2)", "call feats.Item(3)"]);
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_timeout_or_busy_refusal_partway_fails_and_releases_every_handle() {
    let mut fake = model();
    fake.set("f2", "Status", Answer::Fail(timeout));
    let (read, leftover) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap_err(),
        BackendError::Timeout {
            what: "Feature.Status".to_owned(),
            waited: Duration::from_millis(250)
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert!(!fake.log().iter().any(|l| l.contains("Item(4)")), "stopped at the timeout");
    let mut fake = model();
    fake.set("plane", "Name", Answer::Fail(server_busy));
    let (read, leftover) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::Busy);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert!(!fake.log().iter().any(|l| l.contains("Item(3)")), "stopped at the refusal");
    let mut fake = model();
    fake.set("sel", "Count", Answer::Fail(timeout));
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::Timeout);
    assert_eq!(fake.live(), 0);
}

/// An object that went away partway through either reader is not found, never disconnected,
/// and every handle is released.
#[test]
fn an_object_gone_partway_is_not_found_and_releases_every_handle() {
    let mut fake = model();
    fake.set("f2", "Status", Answer::Fail(object_gone));
    let (read, leftover) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap_err(), went_away("Feature.Status"));
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    let mut fake = model();
    fake.set("plane", "Name", Answer::Fail(object_gone));
    let (read, leftover) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
}

/// Whether the selection or the feature list of the scripted object `id` was read.
fn contents_read(fake: &Fake, id: &str) -> bool {
    fake.log().iter().any(|l| {
        l.contains(&format!("{id}.SelectSet")) || l.contains(&format!("{id}.DesignEdgebarFeatures"))
    })
}

#[test]
fn a_wrong_kind_reads_nothing_more() {
    let mut fake = model();
    fake.obj("app", "ActiveDocument", "asm");
    fake.obj("asm", "DesignEdgebarFeatures", "feats");
    let (read, leftover) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap(),
        DocumentRead::WrongKind {
            document: DocumentHeader {
                name: Some("Frame.asm".to_owned()),
                kind: Some(DocumentKind::Assembly)
            }
        }
    );
    assert!(!contents_read(&fake, "asm"), "{:?}", fake.log());
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    // A synchronous part: refused as well.
    let mut fake = model();
    fake.int("part", "Type", 8);
    let (read, _) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert!(matches!(read.unwrap(), DocumentRead::WrongKind { .. }));
    assert!(!contents_read(&fake, "part"));
    // The selection of a viewer.
    fake.int("part", "Type", 12);
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert!(matches!(read.unwrap(), DocumentRead::WrongKind { .. }));
    assert!(!contents_read(&fake, "part"));
    assert_eq!(fake.live(), 0);
}

fn at(index: usize, name: &str, full_path: &str) -> DocumentRef {
    DocumentRef::At { index, name: Some(name.to_owned()), full_path: Some(full_path.to_owned()) }
}

#[test]
fn a_listed_document_is_checked_on_the_object_that_is_read() {
    let mut fake = model();
    fake.obj("asm", "SelectSet", "sel");
    let (read, _) =
        with_reader(&fake, |r| read_selection(r, &at(1, "Frame.asm", "c:/work/FRAME.asm"), ALL));
    let DocumentRead::Read { document, .. } = read.unwrap() else { panic!() };
    assert_eq!(document.kind, Some(DocumentKind::Assembly));
    assert!(contents_read(&fake, "asm") && !contents_read(&fake, "part"));
    assert!(!fake.log().iter().any(|l| l.contains("ActiveDocument")));
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_replaced_document_is_refused_and_nothing_is_read_from_it() {
    // The list showed Old.par at position 0; now Widget.par is there.
    let changed = BackendError::NotFound {
        what: "the document listed at position 1 (the documents changed while reading; call \
               again)"
            .to_owned(),
    };
    let fake = model();
    let old = at(0, "Old.par", "C:\\Work\\Old.par");
    let (read, leftover) = with_reader(&fake, |r| read_features(r, &old, ALL));
    assert_eq!(read.unwrap_err(), changed);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    let (read, leftover) = with_reader(&fake, |r| read_selection(r, &old, ALL));
    assert_eq!(read.unwrap_err(), changed);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert!(!contents_read(&fake, "part"), "{:?}", fake.log());
    // Closed: the position is past the end.
    let (read, _) =
        with_reader(&fake, |r| read_features(r, &at(5, "Gone.par", "C:\\Gone.par"), ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(fake.live(), 0);
}

#[test]
fn no_active_document_and_missing_collections() {
    let mut fake = model();
    fake.set("app", "ActiveDocument", Answer::Val(Value::Nothing));
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap(), DocumentRead::NoActiveDocument);
    let (read, _) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap(), DocumentRead::NoActiveDocument);
    let mut fake = model();
    fake.unset("part", "SelectSet");
    fake.unset("part", "DesignEdgebarFeatures");
    let (read, _) = with_reader(&fake, |r| read_selection(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap_err(),
        BackendError::Unsupported { what: "the document's selection (SelectSet)".to_owned() }
    );
    let (read, _) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap_err(),
        BackendError::Unsupported {
            what: "the document's ordered feature list (DesignEdgebarFeatures)".to_owned()
        }
    );
    // A collection without a count.
    let mut fake = model();
    fake.unset("feats", "Count");
    let (read, _) = with_reader(&fake, |r| read_features(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::Unsupported);
    assert_eq!(fake.live(), 0);
}
