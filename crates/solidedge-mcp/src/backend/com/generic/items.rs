// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM side of `se_items` (issue #90): list a collection in one call.
//!
//! # A listing
//!
//! 1. With `keep`, a `limit` that does not fit in the room the kept handles leave is refused.
//!    Nothing is sent yet.
//! 2. The target is resolved and its live type identity read as for `se_get` (the parent
//!    module); the caller's check says from the index whether it is a collection and how `Item`
//!    is reached. Nothing is sent before it passes.
//! 3. `Count` is read (a refusal of Solid Edge for it is a refusal), then the range is planned;
//!    a `start` past the end is refused.
//! 4. For each index, `Item(i)` (a property get or a method call, as the index says), the
//!    item's live type identity, and each property the check lets through for that type (the
//!    verdicts are asked once per type). The item is then released, or kept with `keep`.
//! 5. A read that fails for one item (Solid Edge refused it, an exception) fills that line or
//!    cell and the listing goes on; a failure that concerns the connection (busy, timeout,
//!    lost, the collection gone) ends it with the items read so far.
//!
//! # Members used
//!
//! `Application.ActiveDocument` (for that target only), the collection's `Count` and `Item`, and
//! the properties asked, after the checks. Nothing is put, saved or closed.

use se_com::automation::{Handle, Target, Value};

use super::super::{Automation, Reader, degrades, fatal};
use super::sending::Sending;
use super::{Asked, Kept, Resolved, Stop, identity, object_type, resolve, send};
use crate::backend::BackendError;
use crate::backend::generic::items::{
    Cell, ItemEntry, ItemsCheck, ItemsListing, ItemsOutcome, ItemsRange, ItemsRefusal, ItemsSpec,
    ListedItem, ListedObject, PropertyCheck, plan_range,
};
use crate::backend::generic::refusal::MemberRef;
use crate::backend::generic::{CallKind, GenericRefusal, GenericValue, HandleText, ObjectType};

/// Why a listing ended before it began: a refusal (an answer) or a failure (an error).
enum Halt {
    Refused(ItemsRefusal),
    Failed(BackendError),
}

impl From<Stop> for Halt {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Refused(refusal) => Self::Refused(refusal.into()),
            Stop::Failed(error) => Self::Failed(error),
        }
    }
}

impl From<GenericRefusal> for Halt {
    fn from(refusal: GenericRefusal) -> Self {
        Self::Refused(refusal.into())
    }
}

impl From<ItemsRefusal> for Halt {
    fn from(refusal: ItemsRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<BackendError> for Halt {
    fn from(error: BackendError) -> Self {
        Self::Failed(error)
    }
}

/// A listing and the checks to run before anything is sent.
#[derive(Clone, Copy)]
pub(in crate::backend::com) struct ItemsAsk<'a> {
    /// The request.
    pub(in crate::backend::com) spec: &'a ItemsSpec,
    /// The caller's index and mode checks.
    pub(in crate::backend::com) check: &'a dyn ItemsCheck,
}

/// Every object in `value`, in order.
fn objects(value: &Value, out: &mut Vec<Handle>) {
    match value {
        Value::Object(handle) => out.push(*handle),
        Value::ObjectArray(handles) => out.extend(handles),
        Value::Array(items) => items.iter().for_each(|item| objects(item, out)),
        _ => {}
    }
}

/// `value` in plain data; `None` when it holds an object.
fn plain_value(value: Value) -> Option<GenericValue> {
    Some(match value {
        Value::Empty => GenericValue::Empty,
        Value::Null => GenericValue::Null,
        Value::Nothing => GenericValue::Nothing,
        Value::Bool(b) => GenericValue::Bool(b),
        Value::Int(n) => GenericValue::Int(n),
        Value::Float(f) => GenericValue::Number(f),
        Value::Str(s) => GenericValue::Text(s),
        Value::Date(d) => GenericValue::Date(d.0),
        Value::Currency(c) => GenericValue::Currency(c.to_string()),
        Value::Decimal(d) => GenericValue::Decimal(d.to_string()),
        Value::Error(code) => GenericValue::ErrorCode(code),
        Value::Object(_) | Value::ObjectArray(_) => return None,
        Value::Array(items) | Value::TypedArray { items, .. } => {
            GenericValue::Array(items.into_iter().map(plain_value).collect::<Option<_>>()?)
        }
    })
}

/// A failed `Item(i)` as the item's line, or the failure that ends the listing.
fn item_failure(stop: Stop) -> Result<ItemEntry, BackendError> {
    match stop {
        Stop::Refused(GenericRefusal::StaleHandle { handle }) => Err(BackendError::NotFound {
            what: format!("the collection behind {handle} is gone; read it again with se_get"),
        }),
        Stop::Refused(refusal) => Ok(ItemEntry::Failed(refusal.to_string())),
        Stop::Failed(BackendError::Failed { cause }) => Ok(ItemEntry::Failed(cause)),
        Stop::Failed(error) => Err(error),
    }
}

/// `Count`, as a number of items.
fn read_count<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    (resolved, at): (Resolved, &MemberRef),
) -> Result<usize, Halt> {
    let args = Sending::Plain(Vec::new());
    let asked = Asked { kind: CallKind::Get, resolved, at, args: &args };
    let (value, _) = send(reader, kept, &asked)?;
    let count = match value {
        Value::Int(n) => usize::try_from(n).ok(),
        _ => None,
    };
    count.ok_or_else(|| {
        let what = format!("{}.{}", at.object.name, at.member);
        BackendError::Failed { cause: format!("{what} answered something other than a count") }
            .into()
    })
}

/// The walk over the items of one listing.
struct Lister<'r, 'a, A: Automation> {
    reader: &'r mut Reader<'a, A>,
    kept: &'r mut Kept,
    resolved: Resolved,
    /// The item member on the collection's type.
    item: MemberRef,
    item_kind: CallKind,
    ask: ItemsAsk<'r>,
    /// The property verdicts of each item type met so far.
    seen: Vec<(ObjectType, Vec<PropertyCheck>)>,
}

impl<A: Automation> Lister<'_, '_, A> {
    /// The items of `range`, and the failure that ended the listing early, when one did.
    fn run(&mut self, range: ItemsRange) -> (Vec<ListedItem>, Option<BackendError>) {
        let mut items = Vec::with_capacity(range.len);
        for index in range.indices() {
            match self.item(index) {
                Ok(entry) => items.push(ListedItem { index, entry }),
                Err(error) => return (items, Some(error)),
            }
        }
        (items, None)
    }

    /// `Item(index)` and what it is; `Err` only for a failure that ends the listing.
    fn item(&mut self, index: usize) -> Result<ItemEntry, BackendError> {
        let position = Value::Int(i64::try_from(index).unwrap_or(i64::MAX));
        let args = Sending::Plain(vec![position]);
        let asked =
            Asked { kind: self.item_kind, resolved: self.resolved, at: &self.item, args: &args };
        let value = match send(&mut *self.reader, &mut *self.kept, &asked) {
            Ok((value, _)) => value,
            Err(stop) => return item_failure(stop),
        };
        if let Value::Object(handle) = value {
            return self.object(handle).map(ItemEntry::Object);
        }
        let entry = match self.plain(value) {
            Some(value) => ItemEntry::NotAnObject(value),
            None => ItemEntry::Failed("it answered several objects, not one".to_owned()),
        };
        Ok(entry)
    }

    /// `value` in plain data, its objects released; `None` when it held any.
    fn plain(&mut self, value: Value) -> Option<GenericValue> {
        let mut handles = Vec::new();
        objects(&value, &mut handles);
        handles.into_iter().for_each(|handle| self.reader.release(handle));
        plain_value(value)
    }

    /// One item object read, then released or kept.
    fn object(&mut self, handle: Handle) -> Result<ListedObject, BackendError> {
        match self.read_object(handle) {
            Ok(object) if self.ask.spec.keep => self.keep(handle, object),
            Ok(object) => {
                self.reader.release(handle);
                Ok(object)
            }
            Err(error) => {
                self.reader.release(handle);
                Err(error)
            }
        }
    }

    /// An item object's type and cells.
    fn read_object(&mut self, handle: Handle) -> Result<ListedObject, BackendError> {
        let object_type = match self.reader.auto.type_identity(Target::Object(handle)) {
            Ok(identity) => identity.map(object_type),
            Err(e) if degrades(&e) => None,
            Err(e) => return Err(fatal(e, "the type information of a listed item")),
        };
        let cells = match &object_type {
            Some(t) => self.cells(handle, t)?,
            None => Vec::new(),
        };
        Ok(ListedObject { object_type, handle: None, cells })
    }

    /// The property verdicts for items of type `object`, asked once per type.
    fn verdicts(&mut self, object: &ObjectType) -> Vec<PropertyCheck> {
        if let Some((_, found)) = self.seen.iter().find(|(t, _)| t == object) {
            return found.clone();
        }
        let (spec, check) = (self.ask.spec, self.ask.check);
        let found: Vec<PropertyCheck> =
            spec.properties.iter().map(|name| check.property(object, name)).collect();
        self.seen.push((object.clone(), found.clone()));
        found
    }

    /// One cell per property asked.
    fn cells(&mut self, handle: Handle, object: &ObjectType) -> Result<Vec<Cell>, BackendError> {
        let verdicts = self.verdicts(object);
        let mut cells = Vec::with_capacity(verdicts.len());
        for verdict in verdicts {
            cells.push(match verdict {
                PropertyCheck::Readable(name) => self.cell(handle, (object, &name))?,
                PropertyCheck::NotOnType => Cell::NotOnType,
                PropertyCheck::IndexFailed(cause) => {
                    Cell::Failed(format!("the API index could not be read ({cause})"))
                }
            });
        }
        Ok(cells)
    }

    /// One property read; `Err` only for a failure that ends the listing.
    fn cell(
        &mut self,
        handle: Handle,
        (object, name): (&ObjectType, &str),
    ) -> Result<Cell, BackendError> {
        self.reader.reads = self.reader.reads.saturating_add(1);
        match self.reader.auto.get(Target::Object(handle), name, &[]) {
            Ok(value) => {
                self.reader.track(&value);
                Ok(match self.plain(value) {
                    Some(value) => Cell::Value(value),
                    None => Cell::Failed("it answered an object, not a plain value".to_owned()),
                })
            }
            Err(e) if degrades(&e) => Ok(Cell::Failed(e.to_string())),
            Err(e) => Err(fatal(e, &format!("{}.{name}", object.name))),
        }
    }

    /// Keeps the item object past the call, as `se_get` keeps its objects.
    fn keep(&mut self, handle: Handle, object: ListedObject) -> Result<ListedObject, BackendError> {
        let text = HandleText::parse(&handle.to_string()).ok_or_else(|| BackendError::Failed {
            cause: format!("an object handle has no usable text: {handle}"),
        })?;
        if self.kept.room() == 0 {
            // The room was checked before anything was sent; the handle is released with the
            // reader's other handles.
            let cause = "no room is left to keep an item".to_owned();
            return Err(BackendError::Failed { cause });
        }
        self.reader.keep(handle);
        self.kept.add(handle);
        Ok(ListedObject { handle: Some(text), ..object })
    }
}

/// Runs one checked listing (see the module docs).
fn list_checked<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    ask: ItemsAsk<'_>,
) -> Result<ItemsListing, Halt> {
    let spec = ask.spec;
    let room = kept.room();
    if spec.keep && spec.most() > room {
        return Err(ItemsRefusal::NoRoom { room, limit: spec.most() }.into());
    }
    let resolved = resolve(reader, kept, &spec.target)?;
    let collection = identity(reader, kept, resolved)?
        .ok_or_else(|| GenericRefusal::Unchecked { target: spec.target.clone() })?;
    let members = ask.check.collection(&collection)?;
    let at = MemberRef { object: collection.clone(), member: members.count.clone() };
    let count = read_count(reader, kept, (resolved, &at))?;
    let range = plan_range(count, spec.start, spec.limit)?;
    let item = MemberRef { object: collection.clone(), member: members.item };
    let item_kind = members.item_kind;
    let seen = Vec::new();
    let (items, stopped) = {
        let mut lister = Lister { reader, kept: &mut *kept, resolved, item, item_kind, ask, seen };
        lister.run(range)
    };
    Ok(ItemsListing { collection, count, range, items, stopped, kept: kept.len() })
}

/// `se_items` on the session.
pub(in crate::backend::com) fn list<A: Automation>(
    reader: &mut Reader<'_, A>,
    kept: &mut Kept,
    ask: ItemsAsk<'_>,
) -> Result<ItemsOutcome, BackendError> {
    match list_checked(reader, kept, ask) {
        Ok(listing) => Ok(ItemsOutcome::Listed(listing)),
        Err(Halt::Refused(refusal)) => Ok(ItemsOutcome::Refused(refusal)),
        Err(Halt::Failed(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests;
