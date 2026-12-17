// SPDX-License-Identifier: MIT OR Apache-2.0
//! The property and variable readers against a scripted [`Automation`] double whose objects
//! are minted handles, so every handle a reader obtains is counted and must be released by the
//! time the reader is gone, after a success and after a failure partway. Names and values are
//! invented.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{Access, AutomationError, Handle, Target, Value};

use super::super::variables::read_variables;
use super::super::{Automation, ItemAccess, Reader};
use super::{read_properties, read_property_sets};
use crate::backend::DocumentRef;
use crate::backend::properties::{
    DocumentHeader, DocumentRead, FieldValue, MAX_KEPT_CHARS, Page, PropertyInfo, PropertyList,
    PropertySetInfo, PropertySetList, SetLookup, Text,
};
use crate::backend::variables::{
    FilterScan, MAX_FILTER_SCAN, OBJECT_TYPE_DIMENSION, OBJECT_TYPE_VARIABLE, VariableInfo,
    VariableKind, VariableQuery, VariableSource, VariableTable,
};
use crate::backend::{BackendError, DialogInfo, DocumentKind, ErrorKind};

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

fn unsupported() -> AutomationError {
    AutomationError::UnsupportedType { vartype: 0x4008, context: "the result".to_owned() }
}

fn server_busy() -> AutomationError {
    AutomationError::ServerBusy {
        member: "Value".to_owned(),
        waited: Duration::from_millis(900),
        hresult: 0x8001_010A_u32 as i32,
    }
}

/// A scripted object model: answers per (object, member with arguments), objects minted as
/// handles. Gets and calls are told apart: `Item`, `Query` answer only as calls.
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
        let member = if args.is_empty() {
            name.to_owned()
        } else {
            format!("{name}({})", args.iter().map(arg).collect::<Vec<_>>().join(","))
        };
        self.log.lock().unwrap().push(format!("{kind} {object}.{member}"));
        // The collections' Item and the query are methods; the documents' Item is a property.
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

/// Two open documents: a saved part (active) and a never-saved assembly; the part has three
/// property sets, the second with four properties, and a variable table of three entries.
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
    f.str("asm", "Name", "Asm1");
    f.str("asm", "FullName", "Asm1");
    f.str("asm", "Path", "");
    f.int("asm", "Type", 3);
    // Property sets.
    f.obj("part", "Properties", "sets");
    f.int("sets", "Count", 3);
    for (i, (name, count)) in [("Summary", 2), ("Custom", 4), ("Project", 0)].iter().enumerate() {
        let id = format!("set{i}");
        f.obj("sets", &format!("Item({})", i.checked_add(1).unwrap()), &id);
        f.str(&id, "Name", name);
        f.int(&id, "Count", *count);
    }
    let props: [(&str, Answer); 4] = [
        ("Supplier", Answer::Val(Value::Str("Acme \"Tools\"".to_owned()))),
        ("Mass", Answer::Val(Value::Float(1.5))),
        ("Released", Answer::Val(Value::Date(se_com::automation::OleDate(46_024.5)))),
        ("Blob", Answer::Fail(unsupported)),
    ];
    for (i, (name, value)) in props.into_iter().enumerate() {
        let id = format!("p{i}");
        f.obj("set1", &format!("Item({})", i.checked_add(1).unwrap()), &id);
        f.str(&id, "Name", name);
        f.set(&id, "Value", value);
    }
    // Variables.
    f.obj("part", "Variables", "vars");
    f.obj("vars", "Query(\"*\",2,3,true)", "list");
    f.int("list", "Count", 3);
    let vars: [(&str, i64, f64, i64, &str, i64, &str); 3] = [
        ("Width", OBJECT_TYPE_VARIABLE, 0.05, 1, "", 1, "W"),
        ("V12", OBJECT_TYPE_DIMENSION, 0.1, 1, "Width*2", 0, ""),
        ("Turn", OBJECT_TYPE_VARIABLE, 1.25, 2, "", 0, ""),
    ];
    for (i, (name, kind, value, units, formula, expose, expose_name)) in vars.iter().enumerate() {
        let id = format!("v{i}");
        f.obj("list", &format!("Item({})", i.checked_add(1).unwrap()), &id);
        f.int(&id, "Type", *kind);
        f.str(&id, "DisplayName", name);
        f.set(&id, "Value", Answer::Val(Value::Float(*value)));
        f.int(&id, "UnitsType", *units);
        f.str(&id, "Formula", formula);
        f.int(&id, "Expose", *expose);
        f.str(&id, "ExposeName", expose_name);
    }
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

fn part() -> DocumentHeader {
    DocumentHeader { name: Some("Widget.par".to_owned()), kind: Some(DocumentKind::Part) }
}

fn t(text: &str) -> Option<Text> {
    Some(Text::new(text))
}

const ALL: Page = Page { offset: 0, limit: 100 };

#[test]
fn property_sets_are_listed_with_their_sizes_and_every_handle_is_released() {
    let fake = model();
    let (read, leftover) = with_reader(&fake, |r| read_property_sets(r, &DocumentRef::Active, ALL));
    assert_eq!(
        read.unwrap(),
        DocumentRead::Read {
            document: part(),
            data: PropertySetList {
                total: 3,
                offset: 0,
                sets: vec![
                    PropertySetInfo { name: t("Summary"), count: Some(2) },
                    PropertySetInfo { name: t("Custom"), count: Some(4) },
                    PropertySetInfo { name: t("Project"), count: Some(0) },
                ],
                unreadable: 0,
            },
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    // Item is called as a method, 1-based; nothing but gets and Item calls.
    let calls: Vec<String> = fake.log().into_iter().filter(|l| l.starts_with("call ")).collect();
    assert_eq!(calls, ["call sets.Item(1)", "call sets.Item(2)", "call sets.Item(3)"]);
}

#[test]
fn a_window_of_sets_reads_only_its_items() {
    let fake = model();
    let page = Page { offset: 1, limit: 1 };
    let (read, _) = with_reader(&fake, |r| read_property_sets(r, &DocumentRef::Active, page));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!((data.total, data.offset, data.sets.len()), (3, 1, 1));
    assert_eq!(data.sets[0].name, t("Custom"));
    let items: Vec<String> = fake.log().into_iter().filter(|l| l.contains("sets.Item")).collect();
    assert_eq!(items, ["call sets.Item(2)"]);
    assert_eq!(fake.live(), 0);
}

#[test]
fn one_set_is_found_ignoring_case_with_typed_values() {
    let fake = model();
    let (read, _) = with_reader(&fake, |r| read_properties(r, &DocumentRef::Active, "CUSTOM", ALL));
    assert_eq!(
        read.unwrap(),
        DocumentRead::Read {
            document: part(),
            data: SetLookup::Found(PropertyList {
                set: t("Custom"),
                total: 4,
                offset: 0,
                items: vec![
                    PropertyInfo {
                        name: t("Supplier"),
                        value: FieldValue::Text(Text::new("Acme \"Tools\""))
                    },
                    PropertyInfo { name: t("Mass"), value: FieldValue::Number(1.5) },
                    PropertyInfo { name: t("Released"), value: FieldValue::Date(46_024.5) },
                    PropertyInfo { name: t("Blob"), value: FieldValue::Unsupported(0x4008) },
                ],
                unreadable: 0,
            }),
        }
    );
    assert_eq!(fake.live(), 0);
    // The search stopped at the set it found.
    assert!(!fake.log().iter().any(|l| l.contains("sets.Item(3)")), "{:?}", fake.log());
}

#[test]
fn a_missing_set_lists_the_names_searched() {
    let fake = model();
    let (read, _) = with_reader(&fake, |r| read_properties(r, &DocumentRef::Active, "Nope", ALL));
    assert_eq!(
        read.unwrap(),
        DocumentRead::Read {
            document: part(),
            data: SetLookup::Missing {
                names: vec![t("Summary"), t("Custom"), t("Project")],
                total: 3
            },
        }
    );
    assert_eq!(fake.live(), 0);
}

#[test]
fn odd_values_and_long_strings() {
    let mut fake = model();
    fake.set("p0", "Value", Answer::Val(Value::Str("x".repeat(MAX_KEPT_CHARS + 10))));
    fake.set("p1", "Value", Answer::Obj("stray".to_owned()));
    fake.set("p2", "Value", Answer::Val(Value::Empty));
    fake.unset("p3", "Value");
    fake.set("set1", "Item(4)", Answer::Val(Value::Int(7)));
    let (read, _) = with_reader(&fake, |r| read_properties(r, &DocumentRef::Active, "custom", ALL));
    let DocumentRead::Read { data: SetLookup::Found(list), .. } = read.unwrap() else { panic!() };
    let FieldValue::Text(long) = &list.items[0].value else { panic!() };
    assert_eq!((long.chars, long.text.chars().count()), (MAX_KEPT_CHARS + 10, MAX_KEPT_CHARS));
    assert_eq!(list.items[1].value, FieldValue::Object);
    assert_eq!(list.items[2].value, FieldValue::Empty);
    // Not an object where a property was expected: unreadable, counted.
    assert_eq!(list.items[3], PropertyInfo { name: None, value: FieldValue::Unknown });
    assert_eq!(list.unreadable, 1);
    assert_eq!(fake.live(), 0, "the stray object was released");
}

fn at(index: usize, name: &str, full_path: &str) -> DocumentRef {
    DocumentRef::At { index, name: Some(name.to_owned()), full_path: Some(full_path.to_owned()) }
}

/// Whether any member of the scripted object `id` other than its identity was read.
fn contents_read(fake: &Fake, id: &str) -> bool {
    fake.log()
        .iter()
        .any(|l| l.contains(&format!("{id}.Properties")) || l.contains(&format!("{id}.Variables")))
}

#[test]
fn a_listed_document_is_read_after_checking_it_on_the_same_object() {
    let mut fake = model();
    fake.obj("asm", "Variables", "vars");
    // A saved document by its listed position and full path (compared like Windows paths).
    let (read, _) = with_reader(&fake, |r| {
        read_property_sets(r, &at(0, "Widget.par", "c:/work/WIDGET.par"), ALL)
    });
    assert!(matches!(read.unwrap(), DocumentRead::Read { document, .. } if document == part()));
    assert!(!fake.log().iter().any(|l| l.contains("ActiveDocument")));
    // The documents' Item is read once, at the listed position (1-based), and nothing else.
    let items: Vec<String> = fake.log().into_iter().filter(|l| l.contains("docs.Item")).collect();
    assert_eq!(items, ["get docs.Item(1)"]);
    assert_eq!(fake.live(), 0);
    // The never-saved assembly: by name, and only while its folder is empty.
    let (read, _) = with_reader(&fake, |r| read_variables(r, &at(1, "asm1", ""), &query(None)));
    let DocumentRead::Read { document, .. } = read.unwrap() else { panic!() };
    assert_eq!(document.kind, Some(DocumentKind::Assembly));
    assert_eq!(fake.live(), 0);
}

fn changed(position: usize) -> BackendError {
    BackendError::NotFound {
        what: format!(
            "the document listed at position {position} (the documents changed while reading; \
             call again)"
        ),
    }
}

#[test]
fn a_replaced_document_is_refused_and_nothing_is_read_from_it() {
    // The list showed Old.par at position 0; now Widget.par is there.
    let fake = model();
    let (read, leftover) =
        with_reader(&fake, |r| read_property_sets(r, &at(0, "Old.par", "C:\\Work\\Old.par"), ALL));
    assert_eq!(read.unwrap_err(), changed(1));
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert!(!contents_read(&fake, "part"), "{:?}", fake.log());
    // Saved since it was listed as never saved, or the other way round: refused too.
    let (read, _) =
        with_reader(&fake, |r| read_variables(r, &at(0, "Widget.par", ""), &query(None)));
    assert_eq!(read.unwrap_err(), changed(1));
    let (read, _) =
        with_reader(&fake, |r| read_property_sets(r, &at(1, "Asm1", "C:\\Work\\Asm1.asm"), ALL));
    assert_eq!(read.unwrap_err(), changed(2));
    // Closed: the position is past the end.
    let (read, _) = with_reader(&fake, |r| {
        read_property_sets(r, &at(2, "Gone.par", "C:\\Work\\Gone.par"), ALL)
    });
    assert_eq!(read.unwrap_err(), changed(3));
    // A listed document with no full path cannot be checked.
    let unchecked =
        DocumentRef::At { index: 0, name: Some("Widget.par".to_owned()), full_path: None };
    let (read, _) = with_reader(&fake, |r| read_property_sets(r, &unchecked, ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::NotFound);
    assert!(!contents_read(&fake, "part") && !contents_read(&fake, "asm"), "{:?}", fake.log());
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_namesake_never_replaces_the_checked_document() {
    // The list showed [Widget.par, Asm1 (never saved)]. Since then a second never-saved Asm1
    // was added after them: the read binds to position 1, the listed one.
    let mut fake = model();
    fake.int("docs", "Count", 3);
    fake.obj("docs", "Item(3)", "twin");
    fake.str("twin", "Name", "Asm1");
    fake.str("twin", "FullName", "Asm1");
    fake.str("twin", "Path", "");
    fake.int("twin", "Type", 3);
    fake.obj("twin", "Variables", "vars");
    fake.obj("asm", "Variables", "vars");
    let (read, _) = with_reader(&fake, |r| read_variables(r, &at(1, "Asm1", ""), &query(None)));
    assert!(matches!(read.unwrap(), DocumentRead::Read { .. }));
    assert!(contents_read(&fake, "asm"), "{:?}", fake.log());
    assert!(!fake.log().iter().any(|l| l.starts_with("get twin.") || l.contains("docs.Item(3)")));
    assert_eq!(fake.live(), 0);
    // The namesake inserted BEFORE it instead: position 1 is now Widget.par, so the read is
    // refused, not redirected to either Asm1.
    let mut fake = model();
    fake.int("docs", "Count", 3);
    fake.obj("docs", "Item(1)", "twin");
    fake.obj("docs", "Item(2)", "part");
    fake.obj("docs", "Item(3)", "asm");
    fake.str("twin", "Name", "Asm1");
    fake.str("twin", "FullName", "Asm1");
    fake.str("twin", "Path", "");
    fake.int("twin", "Type", 3);
    fake.obj("twin", "Variables", "vars");
    fake.obj("asm", "Variables", "vars");
    let (read, _) = with_reader(&fake, |r| read_variables(r, &at(1, "Asm1", ""), &query(None)));
    assert_eq!(read.unwrap_err(), changed(2));
    assert!(!contents_read(&fake, "twin") && !contents_read(&fake, "asm"), "{:?}", fake.log());
    assert_eq!(fake.live(), 0);
}

#[test]
fn no_active_document_and_wrong_kinds_read_nothing_more() {
    let mut fake = model();
    fake.set("app", "ActiveDocument", Answer::Val(Value::Nothing));
    let (read, _) = with_reader(&fake, |r| read_property_sets(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap(), DocumentRead::NoActiveDocument);
    // No documents open: the active document is not even asked for.
    let mut empty = model();
    empty.int("docs", "Count", 0);
    let (read, _) = with_reader(&empty, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    assert_eq!(read.unwrap(), DocumentRead::NoActiveDocument);
    assert!(!empty.log().iter().any(|l| l.contains("ActiveDocument")));
    // A draft has no variable table here; a part viewer no properties.
    let mut fake = model();
    fake.int("part", "Type", 2);
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    assert_eq!(
        read.unwrap(),
        DocumentRead::WrongKind {
            document: DocumentHeader {
                name: Some("Widget.par".to_owned()),
                kind: Some(DocumentKind::Draft)
            }
        }
    );
    assert!(!fake.log().iter().any(|l| l.contains("Variables")), "{:?}", fake.log());
    fake.int("part", "Type", 12);
    let (read, _) = with_reader(&fake, |r| read_property_sets(r, &DocumentRef::Active, ALL));
    assert!(matches!(read.unwrap(), DocumentRead::WrongKind { .. }));
    assert!(!fake.log().iter().any(|l| l.contains("Properties")), "{:?}", fake.log());
    assert_eq!(fake.live(), 0);
}

fn query(filter: Option<&str>) -> VariableQuery {
    VariableQuery { offset: 0, limit: 100, filter: filter.map(str::to_owned) }
}

fn width() -> VariableInfo {
    VariableInfo {
        position: 0,
        kind: Some(VariableKind::Variable),
        name: t("Width"),
        value: FieldValue::Number(0.05),
        units: Some(1),
        formula: t(""),
        exposed: Some(true),
        expose_name: t("W"),
    }
}

#[test]
fn the_variable_table_comes_from_the_query_with_kinds_and_exposed_names() {
    let fake = model();
    let (read, leftover) =
        with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    let DocumentRead::Read { document, data } = read.unwrap() else { panic!() };
    assert_eq!(document, part());
    assert_eq!(data.source, VariableSource::Query);
    assert_eq!(data.total, 3);
    assert_eq!(data.entries[0], width());
    assert_eq!(
        data.entries[1],
        VariableInfo {
            position: 1,
            kind: Some(VariableKind::Dimension),
            name: t("V12"),
            value: FieldValue::Number(0.1),
            units: Some(1),
            formula: t("Width*2"),
            exposed: Some(false),
            expose_name: None,
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    // ExposeName is read only for exposed entries.
    assert!(!fake.log().iter().any(|l| l.contains("v1.ExposeName")));
    assert!(fake.log().contains(&"call vars.Query(\"*\",2,3,true)".to_owned()));
}

#[test]
fn without_the_query_the_collection_is_read() {
    let mut fake = model();
    fake.unset("vars", "Query(\"*\",2,3,true)");
    fake.int("vars", "Count", 1);
    fake.obj("vars", "Item(1)", "v0");
    // An empty display name falls back to the name.
    fake.str("v0", "DisplayName", "");
    fake.str("v0", "Name", "Width");
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(
        data,
        VariableTable {
            source: VariableSource::Collection,
            total: 1,
            offset: 0,
            entries: vec![width()],
            end: 1,
            unreadable: 0,
            filter: None,
        }
    );
    assert_eq!(fake.live(), 0);
}

#[test]
fn an_unreadable_entry_is_left_out_but_the_window_end_counts_it() {
    // Entry 0 is not an object: the window 0..2 yields entry 1 only, and ends at 2.
    let mut fake = model();
    fake.set("list", "Item(1)", Answer::Val(Value::Int(7)));
    let q = VariableQuery { offset: 0, limit: 2, filter: None };
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &q));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(data.entries.iter().map(|e| e.position).collect::<Vec<_>>(), [1]);
    assert_eq!((data.end, data.unreadable, data.total), (2, 1, 3));
    // A window of unreadable entries only still ends after them.
    fake.set("list", "Item(2)", Answer::Val(Value::Int(7)));
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &q));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert!(data.entries.is_empty());
    assert_eq!((data.end, data.unreadable), (2, 2));
    // Filtered: an unreadable entry, or one without a name, cannot be matched and is counted.
    fake.unset("v2", "DisplayName");
    let (read, _) =
        with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(Some("t"))));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(data.filter, Some(FilterScan { scanned: 3, matched: 0 }));
    assert_eq!((data.unreadable, data.end), (3, 0));
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_filter_scans_names_and_reads_only_the_matches_in_the_window() {
    let fake = model();
    let (read, _) =
        with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(Some("I"))));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(data.filter, Some(FilterScan { scanned: 3, matched: 1 }));
    assert_eq!(data.entries, [width()]);
    // The non-matching entries' other members were not read.
    assert!(!fake.log().iter().any(|l| l.contains("v1.Value") || l.contains("v2.Formula")));
    // A window past the first match.
    let q = VariableQuery { offset: 1, limit: 5, filter: Some("t".to_owned()) };
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &q));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(data.filter, Some(FilterScan { scanned: 3, matched: 2 }));
    assert_eq!(data.entries.len(), 1);
    assert_eq!(data.entries[0].name, t("Turn"));
    assert_eq!(data.entries[0].position, 2);
    assert_eq!(fake.live(), 0);
}

#[test]
fn a_filter_scan_stops_at_its_cap() {
    let mut fake = model();
    fake.int("list", "Count", 5000);
    for i in 4..=MAX_FILTER_SCAN + 1 {
        fake.obj("list", &format!("Item({i})"), "v2");
    }
    let (read, _) =
        with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(Some("zzz"))));
    let DocumentRead::Read { data, .. } = read.unwrap() else { panic!() };
    assert_eq!(data.filter, Some(FilterScan { scanned: MAX_FILTER_SCAN, matched: 0 }));
    assert!(!fake.log().iter().any(|l| l.contains(&format!("Item({})", MAX_FILTER_SCAN + 1))));
    assert_eq!(fake.live(), 0);
}

/// An object that went away partway through each reader is not found, never disconnected, and
/// every handle is released.
#[test]
fn an_object_gone_partway_is_not_found_and_releases_every_handle() {
    let mut fake = model();
    fake.set("set1", "Count", Answer::Fail(object_gone));
    let (read, leftover) = with_reader(&fake, |r| read_property_sets(r, &DocumentRef::Active, ALL));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    let mut fake = model();
    fake.set("p2", "Value", Answer::Fail(object_gone));
    let (read, leftover) =
        with_reader(&fake, |r| read_properties(r, &DocumentRef::Active, "Custom", ALL));
    assert_eq!(read.unwrap_err(), went_away("Property.Value"));
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    let mut fake = model();
    fake.set("v1", "Value", Answer::Fail(object_gone));
    let (read, leftover) =
        with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
}

#[test]
fn a_failure_partway_releases_every_handle() {
    // A timeout in the middle of a set's properties.
    let mut fake = model();
    fake.set("p2", "Value", Answer::Fail(timeout));
    let (read, leftover) =
        with_reader(&fake, |r| read_properties(r, &DocumentRef::Active, "Custom", ALL));
    assert_eq!(
        read.unwrap_err(),
        BackendError::Timeout {
            what: "Property.Value".to_owned(),
            waited: Duration::from_millis(250)
        }
    );
    assert_eq!(fake.live(), 0);
    assert!(leftover.is_empty());
    assert!(!fake.log().iter().any(|l| l.contains("Item(4)")), "stopped at the timeout");
    // A busy refusal in the middle of the variable table.
    let mut fake = model();
    fake.set("v1", "Value", Answer::Fail(server_busy));
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    assert_eq!(read.unwrap_err().kind(), ErrorKind::Busy);
    assert_eq!(fake.live(), 0);
    // A missing collection is unsupported, not a crash, and releases too.
    let mut fake = model();
    fake.unset("part", "Variables");
    let (read, _) = with_reader(&fake, |r| read_variables(r, &DocumentRef::Active, &query(None)));
    assert_eq!(
        read.unwrap_err(),
        BackendError::Unsupported { what: "the document's variable table (Variables)".to_owned() }
    );
    assert_eq!(fake.live(), 0);
}
