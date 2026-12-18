// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_items` (issue #90): list a collection object in one call, with the
//! range arithmetic and the checks that need no Solid Edge.
//!
//! # What counts as a collection
//!
//! A type the API index gives a readable `Count` property with no parameters and an `Item`
//! member (method or property) whose first parameter takes an integer or anything. The caller's
//! check ([`ItemsCheck::collection`]) decides that from the index with the generic tools' own
//! signature check, before anything is sent, and answers how `Item` is reached.
//!
//! # The listing
//!
//! `Count` is read, then `Item(i)` for `i` from `start` (1-based, as collections are) for at
//! most `limit` items ([`plan_range`]). For each item its live type is read, and each property
//! asked is read only when the index has it for that type as a readable property with no
//! required parameters and a plain result ([`ItemsCheck::property`]); otherwise its cell says
//! so ([`Cell::NotOnType`]). A read that fails for one item fills that cell or line and the
//! listing goes on; a busy, timed-out or lost Solid Edge ends it with the items read so far
//! ([`ItemsListing::stopped`]).
//!
//! # Handles
//!
//! Items are not kept: each item object is released right after it is read, unless
//! [`ItemsSpec::keep`], in which case each listed item is kept like an object `se_get` returned,
//! under the same cap ([`MAX_KEPT_HANDLES`](super::MAX_KEPT_HANDLES)). A `limit` that does not
//! fit in the room left is refused before anything is sent.

use std::fmt;

use super::{CallKind, GenericRefusal, GenericTarget, GenericValue, HandleText, ObjectType};
use crate::backend::BackendError;

pub use refusal::ItemsRefusal;

mod refusal;

/// The first item listed when `start` is not given: collections are 1-based.
pub const DEFAULT_START: usize = 1;
/// The most items listed when `limit` is not given.
pub const DEFAULT_LIMIT: usize = 20;
/// The most items one call lists.
pub const MAX_LIMIT: usize = 100;
/// The most property names one call reads on each item.
pub const MAX_PROPERTIES: usize = 5;
/// The property read on each item when `properties` is not given.
pub const DEFAULT_PROPERTY: &str = "Name";
/// The member that counts a collection.
pub const COUNT_MEMBER: &str = "Count";
/// The member that returns one item of a collection.
pub const ITEM_MEMBER: &str = "Item";

/// A checked `se_items` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemsSpec {
    /// The collection.
    pub target: GenericTarget,
    /// The first item listed, 1-based (0 is read as 1).
    pub start: usize,
    /// The most items listed, at most [`MAX_LIMIT`].
    pub limit: usize,
    /// The property names read on each item, already checked for their form.
    pub properties: Vec<String>,
    /// Keep each listed item as a handle.
    pub keep: bool,
}

impl ItemsSpec {
    /// The most items this request lists: its `limit`, capped at [`MAX_LIMIT`].
    #[must_use]
    pub fn most(&self) -> usize {
        self.limit.min(MAX_LIMIT)
    }
}

/// The items a listing covers: `len` items from `first` (1-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemsRange {
    /// The first item.
    pub first: usize,
    /// How many items.
    pub len: usize,
}

impl ItemsRange {
    /// The indices, in order.
    pub fn indices(self) -> impl Iterator<Item = usize> {
        self.first..self.first.saturating_add(self.len)
    }

    /// The last item; `None` for an empty range.
    #[must_use]
    pub fn last(self) -> Option<usize> {
        self.len.checked_sub(1).map(|before| self.first.saturating_add(before))
    }
}

/// The items to list of a collection of `count`, from `start` for at most `limit`
/// ([`MAX_LIMIT`] at most). An empty collection lists nothing from 1.
///
/// # Errors
///
/// [`ItemsRefusal::StartBeyond`] when `start` is past the last item (past 1 for an empty
/// collection).
pub fn plan_range(count: usize, start: usize, limit: usize) -> Result<ItemsRange, ItemsRefusal> {
    let first = start.max(DEFAULT_START);
    if first > count.max(DEFAULT_START) {
        return Err(ItemsRefusal::StartBeyond { start: first, count });
    }
    let left = count.saturating_sub(first.saturating_sub(1));
    Ok(ItemsRange { first, len: left.min(limit.min(MAX_LIMIT)) })
}

/// How a collection is listed, as the index says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionMembers {
    /// The counting property's name, as the index resolved it.
    pub count: String,
    /// The item member's name, as the index resolved it.
    pub item: String,
    /// Whether `item` is a property ([`CallKind::Get`]) or a method ([`CallKind::Call`]).
    pub item_kind: CallKind,
}

/// Whether a property is read on an item of some type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyCheck {
    /// It is read, under this name (as the index resolved it).
    Readable(String),
    /// The index does not have it for the type as a readable property with no required
    /// parameters and a plain result.
    NotOnType,
    /// The index could not be read; the cause.
    IndexFailed(String),
}

/// The checks `se_items` runs on live types before anything is sent to them: the index lookups
/// and the permission mode.
pub trait ItemsCheck {
    /// How the collection of type `object` is listed.
    ///
    /// # Errors
    ///
    /// [`ItemsRefusal::NotACollection`] when the index gives the type no `Count` and `Item` as
    /// [`ItemsCheck`] describes, or the generic refusal of an index that cannot be read.
    fn collection(&self, object: &ObjectType) -> Result<CollectionMembers, ItemsRefusal>;

    /// Whether the property `name` is read on an item of type `object`.
    fn property(&self, object: &ObjectType, name: &str) -> PropertyCheck;
}

/// One property of one item.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// Its value.
    Value(GenericValue),
    /// Not read: the index does not have it for the item's type.
    NotOnType,
    /// The read failed; a short sentence why.
    Failed(String),
}

/// An item that is an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedObject {
    /// Its live type identity; `None` when it offers none (then no property is read).
    pub object_type: Option<ObjectType>,
    /// Its handle, when it was kept.
    pub handle: Option<HandleText>,
    /// One cell per property asked, in order; empty when the type is unknown.
    pub cells: Vec<Cell>,
}

/// What `Item(i)` gave.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemEntry {
    /// An object.
    Object(ListedObject),
    /// A value that is not an object.
    NotAnObject(GenericValue),
    /// The read failed; a short sentence why.
    Failed(String),
}

/// One listed item.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedItem {
    /// Its 1-based index.
    pub index: usize,
    /// What it is.
    pub entry: ItemEntry,
}

/// What `se_items` read.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemsListing {
    /// The collection's live type identity.
    pub collection: ObjectType,
    /// What `Count` answered.
    pub count: usize,
    /// The items planned.
    pub range: ItemsRange,
    /// The items read, in order from `range.first`; fewer than planned when it stopped.
    pub items: Vec<ListedItem>,
    /// Why the listing stopped before the end of `range`, when it did.
    pub stopped: Option<BackendError>,
    /// How many handles the generic tools keep now, this listing's included.
    pub kept: usize,
}

impl ItemsListing {
    /// The `start` that lists the next items, when items remain after those read.
    #[must_use]
    pub fn next_start(&self) -> Option<usize> {
        let next = self.range.first.saturating_add(self.items.len());
        (next <= self.count).then_some(next)
    }

    /// Whether the listing stopped because the connection to Solid Edge was lost.
    #[must_use]
    pub fn lost_connection(&self) -> bool {
        matches!(self.stopped, Some(BackendError::Disconnected { .. }))
    }
}

/// The outcome of `se_items` that reached the backend.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemsOutcome {
    /// Nothing was listed.
    Refused(ItemsRefusal),
    /// The listing, maybe cut short.
    Listed(ItemsListing),
}

impl From<GenericRefusal> for ItemsRefusal {
    fn from(refusal: GenericRefusal) -> Self {
        Self::Generic(Box::new(refusal))
    }
}

impl fmt::Display for ItemsRange {
    /// "1 to 12", or "none" for an empty range.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.last() {
            Some(last) => write!(f, "{} to {last}", self.first),
            None => f.write_str("none"),
        }
    }
}

#[cfg(test)]
mod tests;
