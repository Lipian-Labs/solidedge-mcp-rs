// SPDX-License-Identifier: MIT OR Apache-2.0
//! The occurrence readers against a scripted object model shaped like an assembly: documents,
//! the `Occurrences` collection, occurrences, `SubOccurrences` collections and
//! sub-occurrences, with objects as handles minted by `Handle::from_str` so every handle a
//! reader obtains is counted and must be released by the time it returns, also after a
//! failure partway. Every name is invented.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{
    Access, Argument, AutomationError, CallOutputs, Handle, Target, Value,
};

use super::*;
use crate::backend::com::ItemAccess;
use crate::backend::occurrences::file_name;
use crate::backend::{DialogInfo, DocumentKind, ErrorKind};

mod suppressed_tests;

const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;

fn missing() -> AutomationError {
    AutomationError::MemberNotFound {
        member: "x".to_owned(),
        access: Access::Get,
        hresult: DISP_E_MEMBERNOTFOUND,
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

fn exception() -> AutomationError {
    AutomationError::Exception {
        member: "x".to_owned(),
        source: None,
        description: None,
        code: 0,
        scode: 0x8002_0009_u32 as i32,
    }
}

/// One occurrence of the model.
#[derive(Clone)]
struct Node {
    name: String,
    file: String,
    quantity: i64,
    visible: bool,
    reference_only: bool,
    in_reports: bool,
    children: Vec<Node>,
}

fn part(name: &str, file: &str) -> Node {
    Node {
        name: name.to_owned(),
        file: file.to_owned(),
        quantity: 1,
        visible: true,
        reference_only: false,
        in_reports: true,
        children: Vec::new(),
    }
}

fn asm(name: &str, file: &str, children: Vec<Node>) -> Node {
    Node { children, ..part(name, file) }
}

/// `count` instances of `file` named "<stem>:1" to "<stem>:<count>".
fn many(file: &str, count: usize) -> Vec<Node> {
    let stem = file_name(file);
    (1..=count).map(|i| part(&format!("{stem}:{i}"), file)).collect()
}

/// An invented assembly of 4 levels and 263 occurrences: repeated sub-assemblies, a quantity,
/// a reference-only and a not-in-reports occurrence.
fn frame() -> Vec<Node> {
    let axle =
        |i: usize| asm(&format!("Axle.asm:{i}"), "C:\\Lib\\Axle.asm", many("C:\\Lib\\Pin.par", 3));
    let hub = |i: usize| {
        let mut children = many("C:\\Lib\\Bearing.par", 2);
        children.push(axle(1));
        asm(&format!("Hub.asm:{i}"), "C:\\Lib\\Hub.asm", children)
    };
    let wheel = |i: usize| {
        let mut children = vec![part("Rim.par:1", "C:\\Lib\\Rim.par"), hub(1)];
        children.extend(many("C:\\Lib\\Spoke.par", 24));
        asm(&format!("Wheel.asm:{i}"), "C:\\Work\\Wheel.asm", children)
    };
    let gearbox = |i: usize| {
        let mut children = many("C:\\Lib\\Gear.par", 10);
        // The same file in another case: one row.
        children.push(asm("Shaft.asm:1", "C:\\Lib\\Shaft.asm", many("c:\\lib\\KEY.par", 2)));
        children.extend(many("C:\\Lib\\Key.par", 2));
        asm(&format!("Gearbox.asm:{i}"), "C:\\Work\\Gearbox.asm", children)
    };
    let rack = |i: usize| {
        asm(&format!("Rack.asm:{i}"), "C:\\Work\\Rack.asm", many("C:\\Lib\\Slot.par", 30))
    };
    let mut top = vec![part("Base.par:1", "C:\\Work\\Base.par")];
    top.push(Node { quantity: 8, ..part("Bolt.par:1", "C:\\Lib\\Bolt.par") });
    top.extend((1..=4).map(wheel));
    top.extend((1..=2).map(gearbox));
    top.extend((1..=3).map(rack));
    top.push(Node {
        reference_only: true,
        ..asm("Cover.asm:1", "C:\\Work\\Cover.asm", many("C:\\Lib\\Lid.par", 2))
    });
    top.push(Node {
        in_reports: false,
        visible: false,
        ..part("Label.par:1", "C:\\Work\\Label.par")
    });
    top
}

fn count_nodes(nodes: &[Node]) -> usize {
    nodes.iter().map(|n| count_nodes(&n.children).checked_add(1).unwrap()).sum()
}

/// An open document of the model: name, full path, type number, occurrences.
struct Doc {
    name: String,
    full: String,
    kind: i64,
    top: Vec<Node>,
}

/// A scripted Solid Edge holding `docs`, of which `active` is active.
#[derive(Default)]
struct Fake {
    docs: Vec<Doc>,
    active: Option<usize>,
    /// (object id, member) pairs that fail.
    fail: HashMap<(String, String), fn() -> AutomationError>,
    /// Top-level positions whose `Item` is refused.
    refuse_items: Vec<usize>,
    /// What `GetSuppressedComponents` returns.
    suppressed: Vec<suppressed_tests::Hidden>,
    live: Mutex<HashMap<Handle, String>>,
    minted: Mutex<u32>,
    log: Mutex<Vec<String>>,
}

impl Fake {
    fn new(docs: Vec<Doc>, active: Option<usize>) -> Self {
        Self { docs, active, ..Self::default() }
    }

    fn live(&self) -> usize {
        self.live.lock().unwrap().len()
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn fail_on(&mut self, object: &str, member: &str, error: fn() -> AutomationError) {
        self.fail.insert((object.to_owned(), member.to_owned()), error);
    }

    fn mint(&self, id: String) -> Value {
        let mut minted = self.minted.lock().unwrap();
        *minted = minted.wrapping_add(1);
        let handle: Handle = format!("obj-1-1-{}-1", *minted).parse().unwrap();
        self.live.lock().unwrap().insert(handle, id);
        Value::Object(handle)
    }

    /// The node at `path` ("d0:2/1") and its document.
    fn node(&self, id: &str) -> Option<&Node> {
        let (doc, path) = id.split_once(':')?;
        let doc = self.docs.get(doc.strip_prefix('d')?.parse::<usize>().ok()?)?;
        let mut nodes = &doc.top;
        let mut found = None;
        for part in path.split('/') {
            let at: usize = part.parse().ok()?;
            let node = nodes.get(at.checked_sub(1)?)?;
            nodes = &node.children;
            found = Some(node);
        }
        found
    }

    /// The items of collection `id`: "occs:d0" (top level) or "subs:d0:2/1".
    fn items(&self, id: &str) -> Option<(&[Node], String)> {
        if let Some(doc) = id.strip_prefix("occs:") {
            let d: usize = doc.strip_prefix('d')?.parse().ok()?;
            return Some((&self.docs.get(d)?.top, format!("{doc}:")));
        }
        let rest = id.strip_prefix("subs:")?;
        Some((&self.node(rest)?.children, format!("{rest}/")))
    }

    fn answer(
        &self,
        kind: &str,
        object: &str,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        let index = match args {
            [] => None,
            [Value::Int(i)] => Some(usize::try_from(*i).unwrap()),
            other => panic!("unexpected arguments {other:?}"),
        };
        let s = |t: &str| Ok(Value::Str(t.to_owned()));
        let b = |v: bool| Ok(Value::Bool(v));
        match (object, name, index) {
            ("app", "ActiveDocument", None) => match self.active {
                Some(i) => Ok(self.mint(format!("doc{i}"))),
                None => Ok(Value::Nothing),
            },
            ("app", "Documents", None) => Ok(self.mint("docs".to_owned())),
            ("docs", "Count", None) => Ok(Value::Int(self.docs.len() as i64)),
            ("docs", "Item", Some(i)) if kind == "call" && (1..=self.docs.len()).contains(&i) => {
                Ok(self.mint(format!("doc{}", i.checked_sub(1).unwrap())))
            }
            (doc, member, None) if doc.starts_with("doc") && !doc.starts_with("docs") => {
                let d: usize = doc[3..].parse().unwrap();
                let doc_data = &self.docs[d];
                match member {
                    "Name" => s(&doc_data.name),
                    "FullName" => s(&doc_data.full),
                    "Path" => s(doc_data.full.rsplit_once('\\').map_or("", |(f, _)| f)),
                    "Type" => Ok(Value::Int(doc_data.kind)),
                    "Occurrences" => Ok(self.mint(format!("occs:d{d}"))),
                    "GetSuppressedComponents" if kind == "call_by_ref" => {
                        Ok(suppressed_tests::outputs(self))
                    }
                    _ => Err(missing()),
                }
            }
            (coll, "Count", None) if self.items(coll).is_some() => {
                Ok(Value::Int(self.items(coll).unwrap().0.len() as i64))
            }
            (coll, "Item", Some(i)) if kind == "call" && self.items(coll).is_some() => {
                let (items, prefix) = self.items(coll).unwrap();
                if i == 0
                    || i > items.len()
                    || (coll.starts_with("occs:") && self.refuse_items.contains(&i))
                {
                    return Err(exception());
                }
                Ok(self.mint(format!("{prefix}{i}")))
            }
            (id, member, None) if id.starts_with("sup:") => {
                suppressed_tests::member(self, id, member)
            }
            (id, member, None) if self.node(id).is_some() => {
                let node = self.node(id).unwrap();
                let top = !id.contains('/');
                match (member, top) {
                    ("Name", _) => s(&node.name),
                    ("OccurrenceFileName", true) | ("SubOccurrenceFileName", false) => {
                        s(&node.file)
                    }
                    ("Quantity", true) => Ok(Value::Int(node.quantity)),
                    ("Visible", _) => b(node.visible),
                    ("Subassembly", _) => b(!node.children.is_empty()),
                    ("ReferenceOnly", true) => b(node.reference_only),
                    ("IncludeInBom", true) => b(node.in_reports),
                    ("ExcludeFromReports", false) => b(!node.in_reports),
                    ("SubOccurrences", _) => Ok(self.mint(format!("subs:{id}"))),
                    _ => Err(missing()),
                }
            }
            _ => Err(missing()),
        }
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
        let arg = match args {
            [Value::Int(i)] => format!("({i})"),
            _ => String::new(),
        };
        self.log.lock().unwrap().push(format!("{kind} {object}.{name}{arg}"));
        if let Some(f) = self.fail.get(&(object.clone(), name.to_owned())) {
            return Err(f());
        }
        self.answer(kind, &object, name, args)
    }
}

impl Automation for Fake {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.resolve("get", target, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.resolve("call", target, name, args)
    }

    fn call_by_ref(
        &self,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        suppressed_tests::check_arguments(args);
        match self.resolve("call_by_ref", target, name, &[])? {
            Value::Array(outputs) => Ok(CallOutputs { value: Value::Empty, outputs }),
            other => panic!("unexpected answer {other:?}"),
        }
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

fn frame_doc() -> Doc {
    Doc {
        name: "Frame.asm".to_owned(),
        full: "C:\\Work\\Frame.asm".to_owned(),
        kind: 3,
        top: frame(),
    }
}

fn widget_doc() -> Doc {
    Doc {
        name: "Widget.par".to_owned(),
        full: "C:\\Work\\Widget.par".to_owned(),
        kind: 1,
        top: Vec::new(),
    }
}

/// A clock that moves 7 ms each time it is read.
fn ticking() -> impl Fn() -> Duration {
    let ticks = Cell::new(0u64);
    move || {
        let now = ticks.get();
        ticks.set(now.checked_add(1).unwrap());
        Duration::from_millis(now.checked_mul(7).unwrap())
    }
}

/// Run `read` with a fresh reader on `fake`; returns the result and the leftover handles.
fn with_reader<T>(
    fake: &Fake,
    read: impl FnOnce(&mut Reader<'_, Fake>) -> Result<T, BackendError>,
) -> (Result<T, BackendError>, Vec<Handle>) {
    let mut leftover = Vec::new();
    let mut item: Option<ItemAccess> = Some(ItemAccess::MethodCall);
    let result = {
        let mut reader = Reader::new(fake, &mut leftover, &mut item);
        read(&mut reader)
    };
    (result, leftover)
}

fn tree_at(
    fake: &Fake,
    document: &DocumentRef,
    options: &OccurrenceOptions,
) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
    let clock = ticking();
    let (result, leftover) = with_reader(fake, |r| read_occurrences(r, document, options, &clock));
    assert!(leftover.is_empty());
    assert_eq!(fake.live(), 0, "every handle released");
    result
}

fn tree_of(
    fake: &Fake,
    options: &OccurrenceOptions,
) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
    tree_at(fake, &DocumentRef::Active, options)
}

fn bom_at(
    fake: &Fake,
    document: &DocumentRef,
    options: &BomOptions,
) -> Result<DocumentRead<Bom>, BackendError> {
    let clock = ticking();
    let (result, leftover) = with_reader(fake, |r| read_bom(r, document, options, &clock));
    assert!(leftover.is_empty());
    assert_eq!(fake.live(), 0, "every handle released");
    result
}

fn bom_of(fake: &Fake, options: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
    bom_at(fake, &DocumentRef::Active, options)
}

fn options(depth: usize, from: &[usize], max: usize) -> OccurrenceOptions {
    OccurrenceOptions { depth, from: from.to_vec(), max_occurrences: max }
}

fn read<T>(answer: DocumentRead<T>) -> T {
    match answer {
        DocumentRead::Read { data, .. } => data,
        _ => panic!("not read"),
    }
}

fn paths(tree: &OccurrenceTree) -> Vec<String> {
    tree.items.iter().map(|i| crate::live::occurrences::path_text(&i.path)).collect()
}

/// Frame.asm listed at position 1 with its full path.
fn listed_frame() -> DocumentRef {
    DocumentRef::At {
        index: 1,
        name: Some("Frame.asm".to_owned()),
        full_path: Some("C:\\Work\\Frame.asm".to_owned()),
    }
}

#[test]
fn the_model_has_the_intended_shape() {
    assert_eq!(count_nodes(&frame()), 263);
}

#[test]
fn the_top_level_is_read_with_every_field_and_only_gets_and_item_calls() {
    let fake = Fake::new(vec![widget_doc(), frame_doc()], Some(1));
    let DocumentRead::Read { document, data: tree } =
        tree_of(&fake, &options(1, &[], 200)).unwrap()
    else {
        panic!("not read")
    };
    assert_eq!(document.name.as_deref(), Some("Frame.asm"));
    assert_eq!(document.kind, Some(DocumentKind::Assembly));
    assert_eq!(tree.top_level, 13);
    assert_eq!(tree.items.len(), 13);
    assert_eq!(tree.next, None);
    assert_eq!(
        tree.items[1],
        OccurrenceInfo {
            path: vec![2],
            read: true,
            name: Some("Bolt.par:1".to_owned()),
            file: Some("C:\\Lib\\Bolt.par".to_owned()),
            quantity: Some(8),
            visible: Some(true),
            assembly: Some(false),
            reference_only: Some(false),
            in_reports: Some(true),
            children: None,
        }
    );
    // An assembly at the last level shown still says how many sub-occurrences it has.
    assert_eq!(tree.items[2].children, Some(26));
    assert_eq!(tree.items[2].assembly, Some(true));
    assert_eq!(tree.items[12].visible, Some(false));
    assert_eq!(tree.items[12].in_reports, Some(false));
    assert_eq!(tree.items[11].reference_only, Some(true));
    // The clock was read at the start and the end: one tick.
    assert_eq!(tree.stats.elapsed, Duration::from_millis(7));
    assert_eq!(tree.stats.occurrences, 13);
    let log = fake.log();
    assert_eq!(tree.stats.calls, log.len());
    // Only gets, plus the collections' Item and the one call for the suppressed occurrences;
    // never the referenced documents.
    for line in &log {
        let suppressed = line == "call_by_ref doc1.GetSuppressedComponents";
        assert!(line.starts_with("get ") || line.contains(".Item(") || suppressed, "{line}");
        assert!(!line.contains("OccurrenceDocument"), "{line}");
    }
    assert_eq!(
        log[..7],
        [
            "get app.Documents",
            "get docs.Count",
            "get app.ActiveDocument",
            "get doc1.Name",
            "get doc1.Type",
            "get doc1.Occurrences",
            "get occs:d1.Count"
        ]
    );
    // A part occurrence: Item plus seven gets; an assembly two more.
    let bolt: Vec<&String> =
        log.iter().filter(|l| l.contains("d1:2.") || l.ends_with("Item(2)")).collect();
    assert_eq!(bolt.len(), 8, "{bolt:?}");
}

#[test]
fn depth_walks_in_tree_order_and_sub_occurrences_have_their_own_members() {
    let fake = Fake::new(vec![frame_doc()], Some(0));
    let tree = read(tree_of(&fake, &options(4, &[], 1000)).unwrap());
    assert_eq!(tree.items.len(), 263);
    assert_eq!(tree.next, None);
    assert_eq!(
        paths(&tree)[..9],
        ["1", "2", "3", "3/1", "3/2", "3/2/1", "3/2/2", "3/2/3", "3/2/3/1"]
    );
    let pin = &tree.items[8];
    assert_eq!(pin.name.as_deref(), Some("Pin.par:1"));
    assert_eq!(pin.file.as_deref(), Some("C:\\Lib\\Pin.par"));
    // A sub-occurrence offers no quantity and no reference-only state.
    assert_eq!((pin.quantity, pin.reference_only, pin.in_reports), (None, None, Some(true)));
    let log = fake.log();
    assert!(log.contains(&"get d0:3/2/3/1.SubOccurrenceFileName".to_owned()), "{log:?}");
    assert!(log.contains(&"get d0:3/2/3/1.ExcludeFromReports".to_owned()));
    assert!(!log.iter().any(|l| l.contains("/1.OccurrenceFileName")));
    // Depth 2 stops below the second level, counting what is below.
    let fake = Fake::new(vec![frame_doc()], Some(0));
    let tree = read(tree_of(&fake, &options(2, &[], 1000)).unwrap());
    assert!(tree.items.iter().all(|i| i.path.len() <= 2));
    let hub = tree.items.iter().find(|i| i.path == [3, 2]).unwrap();
    assert_eq!(hub.children, Some(3));
}

#[test]
fn the_cap_stops_the_read_and_from_goes_on_exactly_there() {
    let fake = Fake::new(vec![frame_doc()], Some(0));
    let all = read(tree_of(&fake, &options(4, &[], 1000)).unwrap());
    let mut seen = Vec::new();
    let mut from = Vec::new();
    let mut pages = 0;
    loop {
        let fake = Fake::new(vec![frame_doc()], Some(0));
        let page = read(tree_of(&fake, &options(4, &from, 50)).unwrap());
        pages += 1;
        assert!(page.items.len() <= 50);
        assert_eq!(page.stats.occurrences, page.items.len());
        seen.extend(page.items);
        match page.next {
            Some(next) => from = next,
            None => break,
        }
    }
    assert_eq!(pages, 6);
    assert_eq!(seen, all.items, "every occurrence exactly once, in order");
    // A resume reads only its way down, not what came before.
    let fake = Fake::new(vec![frame_doc()], Some(0));
    let page = read(tree_of(&fake, &options(4, &[6, 2, 3], 2)).unwrap());
    assert_eq!(paths(&page), ["6/2/3", "6/2/3/1"]);
    assert_eq!(page.next, Some(vec![6, 2, 3, 2]));
    let items: Vec<String> = fake.log().into_iter().filter(|l| l.contains(".Item(")).collect();
    assert_eq!(
        items,
        [
            "call occs:d0.Item(6)",
            "call subs:d0:6.Item(2)",
            "call subs:d0:6/2.Item(3)",
            "call subs:d0:6/2/3.Item(1)"
        ]
    );
}

#[test]
fn an_unreadable_occurrence_is_neither_repeated_nor_skipped_by_the_next_page() {
    // Pages of 3 over the top level with Item(4) and Item(5) refused: the second page ends on
    // the two unreadable positions and the third goes on at 7, after them.
    let mut seen = Vec::new();
    let mut from = Vec::new();
    loop {
        let mut fake = Fake::new(vec![frame_doc()], Some(0));
        fake.refuse_items = vec![4, 5];
        let page = read(tree_of(&fake, &options(1, &from, 3)).unwrap());
        seen.extend(page.items.iter().map(|i| (i.path.clone(), i.read)));
        match page.next {
            Some(next) => from = next,
            None => break,
        }
    }
    let expected: Vec<(Vec<usize>, bool)> = (1..=13).map(|i| (vec![i], i != 4 && i != 5)).collect();
    assert_eq!(seen, expected, "positions 1 to 13 once each, 4 and 5 as unreadable rows");
    // A window of unreadable occurrences only still says where to go on.
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("occs:d0", "Item", exception);
    let page = read(tree_of(&fake, &options(1, &[], 5)).unwrap());
    assert_eq!(page.items.len(), 5);
    assert!(page.items.iter().all(|i| !i.read));
    assert_eq!(page.next, Some(vec![6]));
}

#[test]
fn a_path_that_does_not_exist_is_not_found() {
    let fake = Fake::new(vec![frame_doc()], Some(0));
    let err = tree_of(&fake, &options(4, &[14], 10)).unwrap_err();
    assert_eq!(
        err,
        BackendError::NotFound {
            what: "occurrence 14 (there are 13 occurrences at that level)".to_owned()
        }
    );
    let err = tree_of(&fake, &options(4, &[3, 2, 9], 10)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Not found: occurrence 3/2/9 (there are 3 occurrences at that level)."
    );
    // Below a part: it has no sub-occurrences collection.
    let err = tree_of(&fake, &options(4, &[1, 1], 10)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
}

#[test]
fn a_part_is_the_wrong_kind_and_nothing_more_is_read() {
    let fake = Fake::new(vec![widget_doc(), frame_doc()], Some(0));
    let widget =
        DocumentHeader { name: Some("Widget.par".to_owned()), kind: Some(DocumentKind::Part) };
    assert_eq!(
        tree_of(&fake, &options(1, &[], 10)).unwrap(),
        DocumentRead::WrongKind { document: widget.clone() }
    );
    assert_eq!(
        fake.log(),
        [
            "get app.Documents",
            "get docs.Count",
            "get app.ActiveDocument",
            "get doc0.Name",
            "get doc0.Type"
        ]
    );
    let none = Fake::new(vec![widget_doc()], None);
    assert_eq!(tree_of(&none, &options(1, &[], 10)).unwrap(), DocumentRead::NoActiveDocument);
    let bom = bom_of(&fake, &bom_options(BomLevels::All, 10)).unwrap();
    assert_eq!(bom, DocumentRead::WrongKind { document: widget });
}

#[test]
fn a_listed_document_is_read_from_the_object_that_was_checked() {
    let fake = Fake::new(vec![widget_doc(), frame_doc()], Some(0));
    let tree = read(tree_at(&fake, &listed_frame(), &options(1, &[], 5)).unwrap());
    assert_eq!(tree.items.len(), 5);
    assert_eq!(tree.next, Some(vec![6]));
    let log = fake.log();
    assert!(log.contains(&"call docs.Item(2)".to_owned()), "{log:?}");
    assert!(log.contains(&"get doc1.FullName".to_owned()));
    assert!(log.contains(&"get doc1.Occurrences".to_owned()));
    assert!(!log.contains(&"get app.ActiveDocument".to_owned()), "the active one is not asked");
}

/// Position 1 now holds `doc`; Frame.asm was listed there. Both tools refuse with NotFound,
/// release everything and never read the other document's occurrences.
fn refused_in_place_of_frame(doc: Doc) {
    let fake = Fake::new(vec![widget_doc(), doc], Some(1));
    let err = tree_at(&fake, &listed_frame(), &options(2, &[], 50)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Not found: the document listed at position 2 (the documents changed while reading; \
         call again)."
    );
    let err = bom_at(&fake, &listed_frame(), &bom_options(BomLevels::All, 50)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert_eq!(fake.live(), 0);
    let log = fake.log();
    assert!(!log.iter().any(|l| l.contains(".Occurrences") || l.contains("occs:")), "{log:?}");
}

#[test]
fn a_replaced_document_is_refused_and_its_occurrences_never_read() {
    refused_in_place_of_frame(Doc {
        name: "Rack.asm".to_owned(),
        full: "C:\\Work\\Rack.asm".to_owned(),
        kind: 3,
        top: frame(),
    });
}

#[test]
fn a_namesake_in_another_folder_is_refused_and_its_occurrences_never_read() {
    refused_in_place_of_frame(Doc {
        name: "Frame.asm".to_owned(),
        full: "D:\\Old\\Frame.asm".to_owned(),
        kind: 3,
        top: frame(),
    });
}

#[test]
fn a_failure_partway_fails_the_call_and_releases_every_handle() {
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("d0:3/2/3/2", "Visible", timeout);
    let err = tree_of(&fake, &options(4, &[], 1000)).unwrap_err();
    assert_eq!(
        err,
        BackendError::Timeout {
            what: "SubOccurrence.Visible".to_owned(),
            waited: Duration::from_millis(250)
        }
    );
    // Four collections and the occurrence were open when it failed.
    assert!(!fake.log().iter().any(|l| l.contains("d0:3/2/3/3")), "stopped at the failure");
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("subs:d0:6", "Count", timeout);
    assert_eq!(
        bom_of(&fake, &bom_options(BomLevels::All, 5000)).unwrap_err().kind(),
        ErrorKind::Timeout
    );
}

/// An object that went away partway through the tree or the bill of materials is not found,
/// never disconnected; `tree_at` and `bom_at` check that every handle was released.
#[test]
fn an_object_gone_partway_is_not_found_and_releases_every_handle() {
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("d0:3/2/3/2", "Visible", object_gone);
    assert_eq!(
        tree_of(&fake, &options(4, &[], 1000)).unwrap_err(),
        went_away("SubOccurrence.Visible")
    );
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("subs:d0:6", "Count", object_gone);
    assert_eq!(
        bom_of(&fake, &bom_options(BomLevels::All, 5000)).unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[test]
fn members_that_are_not_answered_are_unknown() {
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("d0:2", "Quantity", missing);
    fake.fail_on("d0:3", "Name", exception);
    fake.fail_on("d0:3", "SubOccurrences", missing);
    fake.fail_on("occs:d0", "Item", missing);
    let tree = read(tree_of(&fake, &options(2, &[], 1000)).unwrap());
    // Item refused: every top-level occurrence is unreadable, and nothing below is read.
    assert_eq!(tree.items.len(), 13);
    assert!(tree.items.iter().all(|i| !i.read && i.path.len() == 1));
    fake.fail.remove(&("occs:d0".to_owned(), "Item".to_owned()));
    let tree = read(tree_of(&fake, &options(2, &[], 1000)).unwrap());
    assert_eq!(tree.items[1].quantity, None);
    assert_eq!(tree.items[2].name, None);
    assert_eq!((tree.items[2].assembly, tree.items[2].children), (Some(true), None));
    assert_eq!(
        tree.items[3].path,
        [4],
        "an assembly whose sub-occurrences are unknown is not entered"
    );
}

fn bom_options(levels: BomLevels, max: usize) -> BomOptions {
    BomOptions { levels, max_occurrences: max }
}

fn rows(bom: &Bom) -> Vec<(String, u64, Option<bool>)> {
    bom.rows.iter().map(|r| (file_name(&r.file).to_owned(), r.quantity, r.assembly)).collect()
}

#[test]
fn the_bom_multiplies_quantities_down_and_merges_files_ignoring_case() {
    let fake = Fake::new(vec![frame_doc()], Some(0));
    let bom = read(bom_of(&fake, &bom_options(BomLevels::All, 2000)).unwrap());
    let row = |f: &str, q: u64, a: bool| (f.to_owned(), q, Some(a));
    assert_eq!(
        rows(&bom),
        [
            row("Axle.asm", 4, true),
            row("Base.par", 1, false),
            row("Bearing.par", 8, false),
            row("Bolt.par", 8, false),
            row("Gear.par", 20, false),
            row("Gearbox.asm", 2, true),
            row("Hub.asm", 4, true),
            row("KEY.par", 8, false),
            row("Pin.par", 12, false),
            row("Rack.asm", 3, true),
            row("Rim.par", 4, false),
            row("Shaft.asm", 2, true),
            row("Slot.par", 90, false),
            row("Spoke.par", 96, false),
            row("Wheel.asm", 4, true),
        ]
    );
    // Key: two in each shaft and two beside it, in two gearboxes; the first spelling stays.
    let key = bom.rows.iter().find(|r| r.file.ends_with("KEY.par")).unwrap();
    assert_eq!(key.occurrences, 8);
    // The reference-only cover (with its two lids) and the label are left out, not read below.
    assert_eq!(bom.skipped, 2);
    assert!(
        !fake.log().iter().any(|l| l.contains("subs:d0:12")),
        "the cover's contents are not read"
    );
    assert_eq!(bom.stats.occurrences, 261);
    assert!(bom.complete);
    assert_eq!(
        (bom.unknown_quantity, bom.unknown_file, bom.unreadable, bom.too_deep),
        (0, 0, 0, 0)
    );
    // A bill of materials reads neither names nor visibility.
    assert!(!fake.log().iter().any(|l| l.ends_with(".Name") && l.contains("d0:")));
    assert!(!fake.log().iter().any(|l| l.ends_with(".Visible")));
}

#[test]
fn the_top_level_bom_and_a_quantity_on_an_assembly() {
    let mut doc = frame_doc();
    doc.top[2].quantity = 3; // the first wheel counts three times, and so does what it holds
    let fake = Fake::new(vec![doc], Some(0));
    let bom = read(bom_of(&fake, &bom_options(BomLevels::Top, 2000)).unwrap());
    assert_eq!(bom.rows.len(), 5);
    let wheel = bom.rows.iter().find(|r| r.file.ends_with("Wheel.asm")).unwrap();
    assert_eq!((wheel.quantity, wheel.occurrences), (6, 4));
    assert!(
        !fake.log().iter().any(|l| l.contains("subs:")),
        "top level only: nothing below is read"
    );
    let fake = Fake::new(vec![fake.docs.into_iter().next().unwrap()], Some(0));
    let bom = read(bom_of(&fake, &bom_options(BomLevels::All, 2000)).unwrap());
    let spokes = bom.rows.iter().find(|r| r.file.ends_with("Spoke.par")).unwrap();
    assert_eq!(spokes.quantity, 24 * 6);
}

#[test]
fn a_capped_bom_says_it_is_incomplete_and_unknowns_are_counted() {
    let mut fake = Fake::new(vec![frame_doc()], Some(0));
    fake.fail_on("d0:1", "Quantity", missing);
    fake.fail_on("d0:2", "OccurrenceFileName", exception);
    fake.fail_on("subs:d0:3", "Item", exception);
    let bom = read(bom_of(&fake, &bom_options(BomLevels::All, 40)).unwrap());
    assert!(!bom.complete);
    assert_eq!(bom.stats.occurrences, 40);
    assert_eq!(bom.unknown_quantity, 1);
    assert_eq!(bom.unknown_file, 1);
    // The first wheel's 26 sub-occurrences could not be returned.
    assert_eq!(bom.unreadable, 26);
    assert_eq!(bom.stats.elapsed, Duration::from_millis(7));
}

#[test]
fn com_backend_reports_not_running_for_both_reads() {
    use crate::backend::{Backend, ComBackend};
    // Registered on every Windows, but in-process: never in the running object table.
    let backend = ComBackend::with_prog_id("Scripting.Dictionary", Duration::from_secs(5));
    let err = backend.occurrences(&DocumentRef::Active, &options(1, &[], 10)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotRunning);
    let err = backend.bom(&DocumentRef::Active, &bom_options(BomLevels::All, 10)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotRunning);
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
