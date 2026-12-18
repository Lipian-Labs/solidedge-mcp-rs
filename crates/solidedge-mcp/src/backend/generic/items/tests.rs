// SPDX-License-Identifier: MIT OR Apache-2.0
//! The range arithmetic of `se_items` and its refusals, with hand-written expected text. Every
//! name is invented.

use super::*;

fn range(first: usize, len: usize) -> ItemsRange {
    ItemsRange { first, len }
}

#[test]
fn ranges_follow_start_limit_and_count() {
    let beyond = |start, count| Err(ItemsRefusal::StartBeyond { start, count });
    let cases: [(usize, usize, usize, Result<ItemsRange, ItemsRefusal>); 12] = [
        // (count, start, limit, expected)
        (12, DEFAULT_START, DEFAULT_LIMIT, Ok(range(1, 12))),
        (50, DEFAULT_START, DEFAULT_LIMIT, Ok(range(1, 20))),
        (50, 41, DEFAULT_LIMIT, Ok(range(41, 10))),
        (50, 50, DEFAULT_LIMIT, Ok(range(50, 1))),
        (500, 1, 1000, Ok(range(1, MAX_LIMIT))),
        (3, 0, 2, Ok(range(1, 2))),
        (0, 1, DEFAULT_LIMIT, Ok(range(1, 0))),
        (3, 1, 0, Ok(range(1, 0))),
        (12, 13, DEFAULT_LIMIT, beyond(13, 12)),
        (0, 2, DEFAULT_LIMIT, beyond(2, 0)),
        (1, 2, 1, beyond(2, 1)),
        (100, 101, MAX_LIMIT, beyond(101, 100)),
    ];
    for (count, start, limit, expected) in cases {
        assert_eq!(plan_range(count, start, limit), expected, "{count} {start} {limit}");
    }
}

#[test]
fn a_range_knows_its_indices_and_last_item() {
    assert_eq!(range(3, 3).indices().collect::<Vec<_>>(), [3, 4, 5]);
    assert_eq!(range(3, 3).last(), Some(5));
    assert_eq!(range(1, 0).indices().count(), 0);
    assert_eq!(range(1, 0).last(), None);
    assert_eq!(range(3, 3).to_string(), "3 to 5");
    assert_eq!(range(1, 0).to_string(), "none");
}

fn listing(count: usize, range: ItemsRange, read: usize) -> ItemsListing {
    let item = |index| ListedItem { index, entry: ItemEntry::Failed("x".to_owned()) };
    ItemsListing {
        collection: ObjectType { name: "Lines".to_owned(), library: "DemoLib".to_owned() },
        count,
        range,
        items: range.indices().take(read).map(item).collect(),
        stopped: None,
        kept: 0,
    }
}

#[test]
fn the_next_start_follows_the_items_read() {
    assert_eq!(listing(12, range(1, 12), 12).next_start(), None);
    assert_eq!(listing(50, range(1, 20), 20).next_start(), Some(21));
    assert_eq!(listing(50, range(1, 20), 7).next_start(), Some(8), "stopped after 7");
    assert_eq!(listing(0, range(1, 0), 0).next_start(), None);
    let mut lost = listing(5, range(1, 5), 2);
    assert!(!lost.lost_connection());
    lost.stopped = Some(BackendError::Disconnected { detail: "x".to_owned() });
    assert!(lost.lost_connection());
}

#[test]
fn refusals_say_what_to_do() {
    let lines = ObjectType { name: "Widget".to_owned(), library: "DemoLib".to_owned() };
    let cases = [
        (
            ItemsRefusal::NotACollection(lines),
            "Widget (library DemoLib) is not a collection the index knows (no Count and Item); \
             nothing was sent. se_api_type with name \"Widget\" and library \"DemoLib\" lists \
             its members.",
        ),
        (
            ItemsRefusal::StartBeyond { start: 13, count: 12 },
            "`start` is 13, but the collection holds 12 items; give a start from 1 to 12.",
        ),
        (
            ItemsRefusal::StartBeyond { start: 2, count: 1 },
            "`start` is 2, but the collection holds 1 item; give a start from 1 to 1.",
        ),
        (
            ItemsRefusal::StartBeyond { start: 2, count: 0 },
            "`start` is 2, but the collection is empty; start 1 lists it (no items).",
        ),
        (
            ItemsRefusal::NoRoom { room: 4, limit: 20 },
            "With `keep`, each listed item is kept as a handle, and only 4 more fit (60 of 64 \
             in use), so `limit` 20 does not fit; nothing was sent. Give `limit` 4 or less, or \
             call se_release first.",
        ),
        (
            ItemsRefusal::NoRoom { room: 0, limit: 1 },
            "With `keep`, each listed item is kept as a handle, but all 64 handles are in use; \
             nothing was sent. Call se_release first, or list without `keep`.",
        ),
        (
            ItemsRefusal::from(GenericRefusal::NoActiveDocument),
            "No document is active in Solid Edge, so `active_document` names nothing. Open or \
             activate one, or use `application`.",
        ),
    ];
    for (refusal, expected) in cases {
        assert_eq!(refusal.to_string(), expected);
    }
}

#[test]
fn the_limit_is_capped() {
    let spec = |limit| ItemsSpec {
        target: GenericTarget::Application,
        start: DEFAULT_START,
        limit,
        properties: vec![DEFAULT_PROPERTY.to_owned()],
        keep: false,
    };
    assert_eq!(spec(7).most(), 7);
    assert_eq!(spec(MAX_LIMIT + 1).most(), MAX_LIMIT);
}
