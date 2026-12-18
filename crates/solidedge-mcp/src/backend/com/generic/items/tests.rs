// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_items` against a scripted [`Automation`] double: a collection of three items of two
//! invented types, one type lacking a property and one item whose property read fails. Every
//! handle is counted, so the tests see items released unless kept, and nothing sent before the
//! checks pass. Every name is invented.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{Access, AutomationError, Handle, Target, TypeIdentity, Value};

use super::super::super::{Automation, ItemAccess, Reader};
use super::super::Kept;
use super::{ItemsAsk, list};
use crate::backend::generic::items::{
    Cell, CollectionMembers, ItemEntry, ItemsCheck, ItemsListing, ItemsOutcome, ItemsRange,
    ItemsRefusal, ItemsSpec, ListedItem, ListedObject, PropertyCheck,
};
use crate::backend::generic::{
    CallKind, GenericTarget, GenericValue, HandleText, MAX_KEPT_HANDLES, ObjectType,
};
use crate::backend::{BackendError, DialogInfo};

const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;
/// The library of every invented type.
const LIB: &str = "DemoLib";
/// The invented type of each object id.
const TYPES: [(&str, &str); 5] = [
    ("app", "Application"),
    ("lines", "Lines"),
    ("line1", "Line"),
    ("arc2", "Arc"),
    ("line3", "Line"),
];
/// What `Lines.Item(i)` answers, by `i - 1`.
const ITEMS: [&str; 3] = ["line1", "arc2", "line3"];
/// The code of the invented exception.
const FAILURE_CODE: u16 = 7;
/// How long a scripted timeout waited.
const WAITED: Duration = Duration::from_millis(100);

/// A scripted object model.
#[derive(Default)]
struct Fake {
    live: Mutex<HashMap<Handle, &'static str>>,
    minted: Mutex<u32>,
    /// Every get and call, as "get lines.Count".
    log: Mutex<Vec<String>>,
    /// Every get and call on this object times out.
    time_out_on: Option<&'static str>,
}

impl Fake {
    fn live(&self) -> usize {
        self.live.lock().unwrap().len()
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn mint(&self, id: &'static str) -> Value {
        let mut minted = self.minted.lock().unwrap();
        *minted = minted.wrapping_add(1);
        let handle: Handle = format!("obj-1-1-{}-1", *minted).parse().unwrap();
        self.live.lock().unwrap().insert(handle, id);
        Value::Object(handle)
    }

    fn id(&self, target: Target) -> Result<&'static str, AutomationError> {
        match target {
            Target::Root => Ok("app"),
            Target::Object(handle) => self
                .live
                .lock()
                .unwrap()
                .get(&handle)
                .copied()
                .ok_or(AutomationError::StaleHandle { handle }),
        }
    }

    fn item(&self, args: &[Value]) -> Option<Value> {
        let Some(Value::Int(at)) = args.first() else { return None };
        let id = *ITEMS.get(usize::try_from(*at).ok()?.checked_sub(1)?)?;
        Some(self.mint(id))
    }

    fn answer(
        &self,
        kind: &str,
        target: Target,
        asked: (&str, &[Value]),
    ) -> Result<Value, AutomationError> {
        let (name, args) = asked;
        let id = self.id(target)?;
        self.log.lock().unwrap().push(format!("{kind} {id}.{name}"));
        if self.time_out_on == Some(id) {
            return Err(AutomationError::Timeout { member: name.to_owned(), waited: WAITED });
        }
        let value = match (kind, id, name) {
            ("get", "lines", "Count") => Some(Value::Int(3)),
            ("call", "lines", "Item") => self.item(args),
            ("get", "line1", "Name") => Some(Value::Str("Line 1".to_owned())),
            ("get", "line3", "Name") => Some(Value::Str("Line 3".to_owned())),
            ("get", "line1", "Length") => Some(Value::Float(0.5)),
            ("get", "arc2", "Length") => Some(Value::Float(0.25)),
            ("get", "line3", "Length") => {
                return Err(AutomationError::Exception {
                    member: name.to_owned(),
                    source: None,
                    description: Some("invented failure".to_owned()),
                    code: FAILURE_CODE,
                    scode: 0,
                });
            }
            _ => None,
        };
        value.ok_or_else(|| AutomationError::MemberNotFound {
            member: name.to_owned(),
            access: if kind == "get" { Access::Get } else { Access::Call },
            hresult: DISP_E_MEMBERNOTFOUND,
        })
    }
}

impl Automation for Fake {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.answer("get", target, (name, args))
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.answer("call", target, (name, args))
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

    fn type_identity(&self, target: Target) -> Result<Option<TypeIdentity>, AutomationError> {
        let id = self.id(target)?;
        Ok(TYPES
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, name)| TypeIdentity { name: (*name).to_owned(), library: LIB.to_owned() }))
    }
}

/// The index and mode check: `Lines` is a collection whose `Item` is a method; `Arc` has no
/// `Name`.
struct Check;

impl ItemsCheck for Check {
    fn collection(&self, object: &ObjectType) -> Result<CollectionMembers, ItemsRefusal> {
        if object.name != "Lines" {
            return Err(ItemsRefusal::NotACollection(object.clone()));
        }
        let (count, item) = ("Count".to_owned(), "Item".to_owned());
        Ok(CollectionMembers { count, item, item_kind: CallKind::Call })
    }

    fn property(&self, object: &ObjectType, name: &str) -> PropertyCheck {
        match (object.name.as_str(), name) {
            ("Arc", "Name") => PropertyCheck::NotOnType,
            ("Line" | "Arc", _) => PropertyCheck::Readable(name.to_owned()),
            _ => PropertyCheck::NotOnType,
        }
    }
}

fn object(name: &str) -> ObjectType {
    ObjectType { name: name.to_owned(), library: LIB.to_owned() }
}

fn handle_text(slot: u32) -> HandleText {
    HandleText::parse(&format!("obj-1-1-{slot}-1")).unwrap()
}

/// The collection, minted and kept as `se_get` would have kept it (slot 1).
fn kept_lines(fake: &Fake) -> Kept {
    let Value::Object(lines) = fake.mint("lines") else { panic!("not an object") };
    let mut kept = Kept::default();
    kept.add(lines);
    kept
}

/// A listing of the kept collection from 1, reading `Name` and `Length`.
fn spec(limit: usize, keep: bool) -> ItemsSpec {
    ItemsSpec {
        target: GenericTarget::Handle(handle_text(1)),
        start: 1,
        limit,
        properties: vec!["Name".to_owned(), "Length".to_owned()],
        keep,
    }
}

/// Runs one listing with a reader that is gone when this returns.
fn run(fake: &Fake, kept: &mut Kept, spec: &ItemsSpec) -> Result<ItemsOutcome, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None::<ItemAccess>);
    let mut reader = Reader::new(fake, &mut leftover, &mut item);
    list(&mut reader, kept, ItemsAsk { spec, check: &Check })
}

fn listed(outcome: Result<ItemsOutcome, BackendError>) -> ItemsListing {
    match outcome.unwrap() {
        ItemsOutcome::Listed(listing) => listing,
        ItemsOutcome::Refused(refusal) => panic!("refused: {refusal}"),
    }
}

fn refused(outcome: Result<ItemsOutcome, BackendError>) -> ItemsRefusal {
    match outcome.unwrap() {
        ItemsOutcome::Refused(refusal) => refusal,
        ItemsOutcome::Listed(listing) => panic!("listed: {listing:?}"),
    }
}

fn item(index: usize, name: &str, handle: Option<u32>, cells: Vec<Cell>) -> ListedItem {
    let object_type = Some(object(name));
    let handle = handle.map(handle_text);
    ListedItem { index, entry: ItemEntry::Object(ListedObject { object_type, handle, cells }) }
}

fn text(t: &str) -> Cell {
    Cell::Value(GenericValue::Text(t.to_owned()))
}

fn number(n: f64) -> Cell {
    Cell::Value(GenericValue::Number(n))
}

/// The three items, kept under `handles` when given.
fn three_items(handles: [Option<u32>; 3]) -> Vec<ListedItem> {
    let failed = Cell::Failed("Length raised an exception: invented failure (code 7)".to_owned());
    vec![
        item(1, "Line", handles[0], vec![text("Line 1"), number(0.5)]),
        item(2, "Arc", handles[1], vec![Cell::NotOnType, number(0.25)]),
        item(3, "Line", handles[2], vec![text("Line 3"), failed]),
    ]
}

#[test]
fn items_of_two_types_are_listed_and_released() {
    let fake = Fake::default();
    let mut kept = kept_lines(&fake);
    assert_eq!(fake.live(), 1);
    let listing = listed(run(&fake, &mut kept, &spec(20, false)));
    assert_eq!(
        listing,
        ItemsListing {
            collection: object("Lines"),
            count: 3,
            range: ItemsRange { first: 1, len: 3 },
            items: three_items([None; 3]),
            stopped: None,
            kept: 1,
        }
    );
    assert_eq!(fake.live(), 1, "every item was released");
    assert_eq!(
        fake.log(),
        [
            "get lines.Count",
            "call lines.Item",
            "get line1.Name",
            "get line1.Length",
            "call lines.Item",
            "get arc2.Length",
            "call lines.Item",
            "get line3.Name",
            "get line3.Length",
        ]
    );
}

#[test]
fn with_keep_every_listed_item_is_kept() {
    let fake = Fake::default();
    let mut kept = kept_lines(&fake);
    let listing = listed(run(&fake, &mut kept, &spec(20, true)));
    assert_eq!(listing.items, three_items([Some(2), Some(3), Some(4)]));
    assert_eq!((listing.kept, kept.len(), fake.live()), (4, 4, 4));
}

#[test]
fn keep_with_too_little_room_is_refused_before_anything_is_sent() {
    let fake = Fake::default();
    let mut kept = kept_lines(&fake);
    for slot in 100..100 + MAX_KEPT_HANDLES - 2 {
        kept.add(format!("obj-1-1-{slot}-1").parse().unwrap());
    }
    assert_eq!(kept.room(), 1);
    let refusal = refused(run(&fake, &mut kept, &spec(3, true)));
    assert_eq!(refusal, ItemsRefusal::NoRoom { room: 1, limit: 3 });
    assert!(fake.log().is_empty(), "{:?}", fake.log());
    assert_eq!(fake.live(), 1);
}

#[test]
fn a_type_that_is_no_collection_is_refused_before_anything_is_sent() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let asked = ItemsSpec { target: GenericTarget::Application, ..spec(20, false) };
    let refusal = refused(run(&fake, &mut kept, &asked));
    assert_eq!(refusal, ItemsRefusal::NotACollection(object("Application")));
    assert!(fake.log().is_empty(), "{:?}", fake.log());
}

#[test]
fn a_start_past_the_end_is_refused_after_the_count() {
    let fake = Fake::default();
    let mut kept = kept_lines(&fake);
    let asked = ItemsSpec { start: 4, ..spec(20, false) };
    let refusal = refused(run(&fake, &mut kept, &asked));
    assert_eq!(refusal, ItemsRefusal::StartBeyond { start: 4, count: 3 });
    assert_eq!(fake.log(), ["get lines.Count"]);
}

#[test]
fn a_page_lists_from_start_and_says_what_remains() {
    let fake = Fake::default();
    let mut kept = kept_lines(&fake);
    let asked = ItemsSpec { start: 2, ..spec(1, false) };
    let listing = listed(run(&fake, &mut kept, &asked));
    assert_eq!(listing.range, ItemsRange { first: 2, len: 1 });
    assert_eq!(listing.items, three_items([None; 3])[1..2]);
    assert_eq!(listing.next_start(), Some(3));
    assert_eq!(fake.live(), 1);
}

#[test]
fn a_timeout_mid_listing_ends_it_with_the_items_read() {
    let fake = Fake { time_out_on: Some("arc2"), ..Fake::default() };
    let mut kept = kept_lines(&fake);
    let listing = listed(run(&fake, &mut kept, &spec(20, true)));
    assert_eq!(listing.items, three_items([Some(2), None, None])[..1]);
    assert_eq!(
        listing.stopped,
        Some(BackendError::Timeout { what: "Arc.Length".to_owned(), waited: WAITED })
    );
    assert_eq!(listing.next_start(), Some(2));
    assert_eq!((listing.kept, fake.live()), (2, 2), "the item that timed out was released");
}
