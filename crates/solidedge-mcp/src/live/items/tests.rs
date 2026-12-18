// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_items`' arguments and answer text, with hand-written expected text. Every name is
//! invented.

use super::*;
use crate::backend::generic::items::{ItemsRange, ListedItem};
use crate::backend::generic::{GenericTarget, GenericValue, HandleText, ObjectType};

fn input(target: &str) -> ItemsArgs {
    ItemsArgs { target: target.to_owned(), ..ItemsArgs::default() }
}

fn names(list: &[&str]) -> Option<Vec<String>> {
    Some(list.iter().map(|&n| n.to_owned()).collect())
}

#[test]
fn defaults_fill_the_spec_and_limits_are_held() {
    let spec = spec(&input("application")).unwrap();
    assert_eq!(
        spec,
        ItemsSpec {
            target: GenericTarget::Application,
            start: 1,
            limit: 20,
            properties: vec!["Name".to_owned()],
            keep: false,
        }
    );
    let asked =
        ItemsArgs { start: Some(0), limit: Some(500), keep: Some(true), ..input("application") };
    let spec = super::spec(&asked).unwrap();
    assert_eq!((spec.start, spec.limit, spec.keep), (1, MAX_LIMIT, true));
    let asked = ItemsArgs { limit: Some(0), ..input("application") };
    assert_eq!(super::spec(&asked).unwrap().limit, 1);
}

#[test]
fn properties_are_checked_and_repeats_dropped() {
    let with = |list: &[&str]| ItemsArgs { properties: names(list), ..input("application") };
    let asked = with(&["Name", " name ", "Length"]);
    assert_eq!(spec(&asked).unwrap().properties, ["Name", "Length"]);
    let asked = with(&[]);
    assert!(spec(&asked).unwrap().properties.is_empty());
    let six = with(&["A", "B", "C", "D", "E", "F"]);
    assert_eq!(
        spec(&six),
        Err("`properties` holds 6 names; at most 5 are read on each item.".to_owned())
    );
    let dotted = with(&["Parent.Name"]);
    assert_eq!(
        spec(&dotted),
        Err("\"Parent.Name\" in `properties` is not a property name: give 1 to 128 ASCII \
             letters, digits and _, not starting with a digit."
            .to_owned())
    );
    assert!(spec(&input("Application.Documents")).is_err());
}

fn handle(text: &str) -> HandleText {
    HandleText::parse(text).unwrap()
}

fn object_type(name: &str) -> Option<ObjectType> {
    Some(ObjectType { name: name.to_owned(), library: "DemoLib".to_owned() })
}

fn object(index: usize, name: &str, cells: Vec<Cell>) -> ListedItem {
    let object = ListedObject { object_type: object_type(name), handle: None, cells };
    ListedItem { index, entry: ItemEntry::Object(object) }
}

fn listing(count: usize, range: ItemsRange, items: Vec<ListedItem>) -> ItemsListing {
    let collection = ObjectType { name: "Lines".to_owned(), library: "DemoLib".to_owned() };
    ItemsListing { collection, count, range, items, stopped: None, kept: 1 }
}

fn lines_spec(properties: &[&str]) -> ItemsSpec {
    ItemsSpec {
        target: GenericTarget::Handle(handle("obj-1-1-1-1")),
        start: 1,
        limit: 2,
        properties: properties.iter().map(|&p| p.to_owned()).collect(),
        keep: false,
    }
}

#[test]
fn a_listing_shows_each_item_and_what_remains() {
    let name = |t: &str| Cell::Value(GenericValue::Text(t.to_owned()));
    let items = vec![
        object(1, "Line", vec![name("Line 1"), Cell::Value(GenericValue::Number(0.5))]),
        object(2, "Arc", vec![Cell::NotOnType, Cell::Failed("Length raised an exception".into())]),
    ];
    let listed = listing(12, ItemsRange { first: 1, len: 2 }, items);
    assert_eq!(
        listing_text(&lines_spec(&["Name", "Length"]), &listed),
        "Lines (library DemoLib) on object obj-1-1-1-1: 12 items; showing 1 to 2.\n\
         - 1: Line (library DemoLib), Name = text \"Line 1\", Length = number 0.5\n\
         - 2: Arc (library DemoLib), Name = not on this type, Length = failed (Length raised an \
         exception)\n\
         Next: se_items with start 3 shows more.\n"
    );
}

#[test]
fn odd_items_kept_items_and_a_stop_are_shown() {
    let kept = ListedObject {
        object_type: object_type("Line"),
        handle: Some(handle("obj-1-1-5-1")),
        cells: vec![Cell::NotOnType],
    };
    let bare = ListedObject { object_type: None, handle: None, cells: Vec::new() };
    let items = vec![
        ListedItem { index: 1, entry: ItemEntry::Object(kept) },
        ListedItem { index: 2, entry: ItemEntry::Object(bare) },
        ListedItem { index: 3, entry: ItemEntry::NotAnObject(GenericValue::Int(5)) },
        ListedItem { index: 4, entry: ItemEntry::Failed("Item: it refused".to_owned()) },
    ];
    let mut listed = listing(6, ItemsRange { first: 1, len: 6 }, items);
    listed.kept = 2;
    let detail = "it refused Lines.Item for 5000 ms".to_owned();
    listed.stopped = Some(BackendError::Busy { detail });
    assert_eq!(
        listing_text(&lines_spec(&["Name"]), &listed),
        "Lines (library DemoLib) on object obj-1-1-1-1: 6 items; showing 1 to 6.\n\
         - 1: object obj-1-1-5-1, Line (library DemoLib), Name = not on this type\n\
         - 2: type unknown (it offers no type information), so no property was read\n\
         - 3: not an object: integer 5\n\
         - 4: could not be read (Item: it refused)\n\
         Stopped after 4 of 6 items: Solid Edge is busy (it refused Lines.Item for 5000 ms).\n\
         Kept: 2 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n\
         Next: se_items with start 5 shows more.\n"
    );
}

#[test]
fn an_empty_collection_shows_nothing() {
    let listed = listing(0, ItemsRange { first: 1, len: 0 }, Vec::new());
    let spec = ItemsSpec { target: GenericTarget::Application, ..lines_spec(&["Name"]) };
    assert_eq!(
        listing_text(&spec, &listed),
        "Lines (library DemoLib) on the application: 0 items; nothing to show.\n"
    );
}
