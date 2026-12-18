// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `se_drives` reader against a scripted [`Automation`] double whose objects are minted
//! handles, so every handle the reader obtains is counted and must be released by the time
//! the reader is gone, after a full read, a cut read, a document gone partway and a failure.
//! Names, paths and formulas are invented.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{Access, AutomationError, Handle, Target, Value};

use super::super::{Automation, ItemAccess, Reader};
use super::read_drives;
use crate::backend::drives::{DrivesOptions, DrivesRead, Stop, TableState};
use crate::backend::variables::VariableSource;
use crate::backend::{BackendError, DialogInfo, DocumentKind, DocumentRef, ErrorKind};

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

/// A scripted object model; `Item` of a collection other than `docs`, and `Query`, answer
/// only as calls.
#[derive(Default)]
struct Fake {
    answers: HashMap<(String, String), Answer>,
    live: Mutex<HashMap<Handle, String>>,
    minted: Mutex<u32>,
    log: Mutex<Vec<String>>,
}

fn arg(value: &Value) -> String {
    match value {
        Value::Int(i) => i.to_string(),
        Value::Str(s) => format!("{s:?}"),
        Value::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    }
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
        let member = if args.is_empty() {
            name.to_owned()
        } else {
            format!("{name}({})", args.iter().map(arg).collect::<Vec<_>>().join(","))
        };
        self.log.lock().unwrap().push(format!("{kind} {object}.{member}"));
        let method = matches!(name, "Item" | "Query") && object != "docs";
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

const QUERY: &str = "Query(\"*\",2,3,true)";

/// A document (id, 1-based position, full path, type number) with its entries (name, system
/// name, formula).
fn document(f: &mut Fake, doc: (&str, usize, &str, i64), entries: &[(&str, &str, &str)]) {
    let (id, position, full, kind) = doc;
    f.obj("docs", &format!("Item({position})"), id);
    f.str(id, "Name", full.rsplit('\\').next().unwrap());
    f.str(id, "FullName", full);
    f.str(id, "Path", full.rsplit_once('\\').unwrap().0);
    f.int(id, "Type", kind);
    let vars = format!("{id}-vars");
    let list = format!("{id}-list");
    f.obj(id, "Variables", &vars);
    f.obj(&vars, QUERY, &list);
    f.int(&list, "Count", entries.len() as i64);
    for ((i, position), (name, system, formula)) in (0..).zip(1..).zip(entries) {
        let var = format!("{id}-v{i}");
        f.obj(&list, &format!("Item({position})"), &var);
        f.str(&var, "DisplayName", name);
        f.str(&var, "SystemName", system);
        f.str(&var, "Formula", formula);
        f.set(&var, "Value", Answer::Val(Value::Float(0.5)));
        f.int(&var, "UnitsType", 1);
    }
}

/// Three open documents: an assembly whose variable follows a part, the part (active) that
/// links back up, and a drawing.
fn model() -> Fake {
    let mut f = Fake::default();
    f.obj("app", "Documents", "docs");
    f.int("docs", "Count", 3);
    f.obj("app", "ActiveDocument", "post");
    let top = [("Width", "V1", ""), ("PostH", "V2", "@'C:\\Work\\Post.par'!'B'")];
    document(&mut f, ("top", 1, "C:\\Work\\Top.asm", 3), &top);
    let post = [("REF_W", "V10", "@'C:\\Work\\Top.asm'!'1'"), ("Height", "V11", "")];
    document(&mut f, ("post", 2, "C:\\Work\\Post.par", 1), &post);
    f.obj("docs", "Item(3)", "draft");
    f.str("draft", "Name", "Post.dft");
    f.str("draft", "FullName", "C:\\Work\\Post.dft");
    f.str("draft", "Path", "C:\\Work");
    f.int("draft", "Type", 2);
    f.obj("top", "Occurrences", "occs");
    f.int("occs", "Count", 1);
    f.obj("occs", "Item(1)", "o1");
    f.str("o1", "OccurrenceFileName", "C:\\Work\\Post.par");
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

type Outcome = (Result<DrivesRead, BackendError>, Vec<Handle>);

fn drives(fake: &Fake, options: DrivesOptions) -> Outcome {
    with_reader(fake, |r| read_drives(r, &DocumentRef::Active, &options, &|| Duration::ZERO))
}

#[test]
fn every_open_document_is_read_with_the_active_one_first() {
    let fake = model();
    let (read, leftover) = drives(&fake, DrivesOptions::default());
    let read = read.unwrap();
    assert_eq!(read.open, 3);
    assert_eq!(read.stopped, None);
    let names: Vec<_> = read.documents.iter().map(|d| d.name.clone().unwrap()).collect();
    assert_eq!(names, ["Post.par", "Top.asm", "Post.dft"]);
    let post = &read.documents[0];
    assert!(post.focus);
    assert_eq!(post.index, Some(1));
    assert_eq!(post.kind, Some(DocumentKind::Part));
    assert_eq!(post.source, VariableSource::Query);
    assert_eq!(post.entries[0].system_name.as_deref(), Some("V10"));
    assert_eq!(post.entries[0].value, Some(0.5));
    assert_eq!(post.children, None, "parts have no occurrences");
    let top = &read.documents[1];
    assert_eq!(top.full_path.as_deref(), Some("C:\\Work\\Top.asm"));
    assert_eq!(top.children.as_ref().unwrap().files, ["C:\\Work\\Post.par"]);
    assert_eq!(read.documents[2].state, TableState::NoTable);
    assert!(read.is_complete());
    assert_eq!(read.stats.entries, 4);
    assert!(read.stats.calls > 0);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    // The active document is read once: its variables are asked for once.
    let asked = fake.log().iter().filter(|l| l.contains("post.Variables")).count();
    assert_eq!(asked, 1);
    assert!(!fake.log().iter().any(|l| l.contains("draft.Variables")));
}

#[test]
fn an_assembly_without_links_does_not_read_its_occurrences() {
    let mut fake = model();
    fake.str("top-v1", "Formula", "Width / 2");
    let (read, _) = drives(&fake, DrivesOptions::default());
    assert_eq!(read.unwrap().documents[1].children, None);
    assert!(!fake.log().iter().any(|l| l.contains("Occurrences")));
    assert_eq!(fake.live(), 0);
}

#[test]
fn caps_cut_entries_and_documents() {
    let fake = model();
    let options = DrivesOptions { max_entries: 1, max_documents: 1, ..DrivesOptions::default() };
    let (read, _) = drives(&fake, options);
    let read = read.unwrap();
    assert_eq!(read.documents.len(), 1);
    assert_eq!(read.documents[0].entries.len(), 1);
    assert_eq!(read.documents[0].cut, Some(Stop::Cap));
    assert_eq!(read.stopped, Some(Stop::Cap));
    assert!(!read.is_complete());
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_document_solid_edge_does_not_give_counts_toward_the_cap() {
    let mut fake = model();
    fake.set("docs", "Item(1)", Answer::Val(Value::Empty));
    fake.set("docs", "Item(3)", Answer::Val(Value::Empty));
    let options = DrivesOptions { max_documents: 2, ..DrivesOptions::default() };
    let read = drives(&fake, options).0.unwrap();
    assert_eq!(read.documents.len(), 2, "{:?}", read.documents);
    assert_eq!(read.stopped, Some(Stop::Cap));
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_document_gone_before_it_is_named_is_marked_and_the_rest_is_read() {
    for member in ["Item(1)", "Name"] {
        let mut fake = model();
        let object = if member == "Name" { "top" } else { "docs" };
        fake.set(object, member, Answer::Fail(object_gone));
        let (read, leftover) = drives(&fake, DrivesOptions::default());
        let read = read.unwrap();
        assert_eq!(read.documents[1].state, TableState::Gone, "{member}");
        assert_eq!(read.documents[2].state, TableState::NoTable, "{member}");
        assert!(!read.is_complete());
        assert_eq!(fake.live(), 0);
        assert!(leftover.is_empty());
    }
}

#[test]
fn a_formula_not_answered_or_cut_makes_the_read_partial() {
    let long = "1 + ".repeat(2000);
    let cases: [(&str, Answer); 3] = [
        ("Formula", Answer::Fail(missing)),
        ("Formula", Answer::Val(Value::Str(long))),
        ("SystemName", Answer::Fail(missing)),
    ];
    for (member, answer) in cases {
        let mut fake = model();
        fake.set("top-v0", member, answer);
        let read = drives(&fake, DrivesOptions::default()).0.unwrap();
        assert_eq!(read.documents[1].doubtful, 1, "{member}");
        assert_eq!(read.documents[1].entries.len(), 2);
        assert!(!read.is_complete(), "{member}");
    }
    let read = drives(&model(), DrivesOptions::default()).0.unwrap();
    assert!(read.documents.iter().all(|d| d.doubtful == 0));
}

#[test]
fn the_time_limit_stops_the_read() {
    let fake = model();
    let ticks = Cell::new(0u64);
    let clock = || {
        ticks.set(ticks.get() + 1);
        Duration::from_millis(ticks.get())
    };
    let options =
        DrivesOptions { time_limit: Duration::from_millis(3), ..DrivesOptions::default() };
    let (read, _) = with_reader(&fake, |r| read_drives(r, &DocumentRef::Active, &options, &clock));
    let read = read.unwrap();
    assert!(read.documents[0].cut == Some(Stop::Time) || read.stopped == Some(Stop::Time));
    assert!(!read.is_complete());
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_document_gone_partway_is_marked_and_the_rest_is_read() {
    let mut fake = model();
    fake.set("top-list", "Item(2)", Answer::Fail(object_gone));
    let (read, leftover) = drives(&fake, DrivesOptions::default());
    let read = read.unwrap();
    assert_eq!(read.documents[1].state, TableState::Gone);
    assert_eq!(read.documents[2].state, TableState::NoTable);
    assert!(!read.is_complete());
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
}

#[test]
fn with_no_active_document_every_document_is_still_read() {
    let mut fake = model();
    fake.set("app", "ActiveDocument", Answer::Val(Value::Nothing));
    let (read, _) = drives(&fake, DrivesOptions::default());
    let read = read.unwrap();
    assert_eq!(read.focus(), None);
    assert_eq!(read.documents.len(), 3);
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_listed_document_is_the_focus_by_its_position_and_path() {
    let fake = model();
    let target = DocumentRef::At {
        index: 0,
        name: Some("Top.asm".to_owned()),
        full_path: Some("C:\\Work\\Top.asm".to_owned()),
    };
    let (read, _) = with_reader(&fake, |r| {
        read_drives(r, &target, &DrivesOptions::default(), &|| Duration::ZERO)
    });
    let read = read.unwrap();
    assert_eq!(read.focus(), Some(0));
    assert_eq!(read.documents[0].name.as_deref(), Some("Top.asm"));
    assert_eq!(read.documents.len(), 3);
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_timeout_fails_the_call_and_releases_every_handle() {
    let mut fake = model();
    fake.set("post-v1", "Formula", Answer::Fail(timeout));
    let (read, leftover) = drives(&fake, DrivesOptions::default());
    assert_eq!(read.unwrap_err().kind(), ErrorKind::Timeout);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
}
