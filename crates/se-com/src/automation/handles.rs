// SPDX-License-Identifier: MIT OR Apache-2.0
//! The handle table: the objects a session holds, behind ids that cannot be confused.
//!
//! Generic over the stored value so its rules are tested without COM; the worker stores
//! `IDispatch` in it and is the only thread that ever touches it.

use super::error::AutomationError;
use super::value::Handle;

/// The default cap on live handles per session.
pub const DEFAULT_MAX_HANDLES: usize = 4096;

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

pub(crate) struct HandleTable<T> {
    session: u32,
    epoch: u32,
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    live: usize,
    limit: usize,
}

impl<T> HandleTable<T> {
    pub(crate) fn new(session: u32, limit: usize) -> Self {
        Self { session, epoch: 0, slots: Vec::new(), free: Vec::new(), live: 0, limit }
    }

    /// The current connection epoch.
    pub(crate) fn epoch(&self) -> u32 {
        self.epoch
    }

    /// The number of live handles.
    pub(crate) fn len(&self) -> usize {
        self.live
    }

    /// The cap on live handles.
    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// How many more handles fit.
    pub(crate) fn free(&self) -> usize {
        self.limit.saturating_sub(self.live)
    }

    /// Stores `value` and returns its handle; fails (dropping `value`) when the table is full.
    pub(crate) fn insert(&mut self, value: T) -> Result<Handle, AutomationError> {
        if self.live >= self.limit {
            return Err(AutomationError::HandleTableFull { limit: self.limit });
        }
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                let index = u32::try_from(self.slots.len())
                    .map_err(|_| AutomationError::HandleTableFull { limit: self.limit })?;
                self.slots.push(Slot { generation: 0, value: None });
                index
            }
        };
        let slot = self
            .slots
            .get_mut(usize::try_from(index).unwrap_or(usize::MAX))
            .ok_or(AutomationError::HandleTableFull { limit: self.limit })?;
        slot.value = Some(value);
        self.live = self.live.saturating_add(1);
        Ok(Handle {
            session: self.session,
            epoch: self.epoch,
            slot: index,
            generation: slot.generation,
        })
    }

    fn slot_of(&self, handle: Handle) -> Option<usize> {
        (handle.session == self.session && handle.epoch == self.epoch)
            .then(|| usize::try_from(handle.slot).ok())
            .flatten()
    }

    /// The value behind a live handle.
    pub(crate) fn get(&self, handle: Handle) -> Result<&T, AutomationError> {
        self.slot_of(handle)
            .and_then(|i| self.slots.get(i))
            .filter(|slot| slot.generation == handle.generation)
            .and_then(|slot| slot.value.as_ref())
            .ok_or(AutomationError::StaleHandle { handle })
    }

    /// Takes a live handle's value out; the slot's generation moves on, so the id stays dead.
    pub(crate) fn remove(&mut self, handle: Handle) -> Result<T, AutomationError> {
        let index = self.slot_of(handle).ok_or(AutomationError::StaleHandle { handle })?;
        let slot = self
            .slots
            .get_mut(index)
            .filter(|slot| slot.generation == handle.generation && slot.value.is_some())
            .ok_or(AutomationError::StaleHandle { handle })?;
        let value = slot.value.take().ok_or(AutomationError::StaleHandle { handle })?;
        // Wraps after 2^32 releases of one slot; an id that old cannot still be in use in practice.
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(handle.slot);
        self.live = self.live.saturating_sub(1);
        Ok(value)
    }

    /// Drops every value, in slot order, and returns how many there were. Ids stay dead.
    pub(crate) fn clear(&mut self) -> usize {
        let count = self.live;
        let slots = std::mem::take(&mut self.slots);
        // Keep the generations so ids issued before stay stale in this epoch.
        self.slots = slots
            .into_iter()
            .map(|mut slot| {
                if slot.value.take().is_some() {
                    slot.generation = slot.generation.wrapping_add(1);
                }
                slot
            })
            .collect();
        self.free = (0..u32::try_from(self.slots.len()).unwrap_or(u32::MAX)).rev().collect();
        self.live = 0;
        count
    }

    /// Drops every value and starts a new epoch: every id issued so far is stale for good.
    pub(crate) fn new_epoch(&mut self) -> usize {
        let count = self.clear();
        self.slots.clear();
        self.free.clear();
        self.epoch = self.epoch.wrapping_add(1);
        count
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn insert_get_remove() {
        let mut table = HandleTable::new(7, 3);
        let a = table.insert("a").unwrap();
        let b = table.insert("b").unwrap();
        assert_eq!(*table.get(a).unwrap(), "a");
        assert_eq!(*table.get(b).unwrap(), "b");
        assert_eq!(table.len(), 2);
        assert_eq!(table.remove(a).unwrap(), "a");
        assert!(matches!(table.get(a), Err(AutomationError::StaleHandle { .. })));
        assert!(matches!(table.remove(a), Err(AutomationError::StaleHandle { .. })));
        // The slot is reused under a new generation: the old id never names the new value.
        let c = table.insert("c").unwrap();
        assert_eq!(c.slot, a.slot);
        assert_ne!(c, a);
        assert!(table.get(a).is_err());
        assert_eq!(*table.get(c).unwrap(), "c");
    }

    #[test]
    fn full_table_refuses_and_recovers() {
        let mut table = HandleTable::new(1, 2);
        let a = table.insert(1).unwrap();
        table.insert(2).unwrap();
        assert!(matches!(table.insert(3), Err(AutomationError::HandleTableFull { limit: 2 })));
        table.remove(a).unwrap();
        assert_eq!((table.free(), table.limit()), (1, 2));
        table.insert(4).unwrap();
        assert_eq!(table.len(), 2);
        assert_eq!(table.free(), 0);
    }

    #[test]
    fn other_session_and_epoch_are_stale() {
        let mut table = HandleTable::new(1, 10);
        let mut other = HandleTable::new(2, 10);
        let a = table.insert(1).unwrap();
        let b = other.insert(1).unwrap();
        assert_eq!((a.slot, a.generation, a.epoch), (b.slot, b.generation, b.epoch));
        assert!(table.get(b).is_err());
        assert_eq!(table.new_epoch(), 1);
        let c = table.insert(2).unwrap();
        assert_eq!(c.slot, a.slot);
        assert!(table.get(a).is_err());
        assert_eq!(*table.get(c).unwrap(), 2);
    }

    #[test]
    fn clear_drops_every_value() {
        let marker = Rc::new(());
        let mut table = HandleTable::new(1, 10);
        let handles: Vec<_> = (0..5).map(|_| table.insert(Rc::clone(&marker)).unwrap()).collect();
        assert_eq!(Rc::strong_count(&marker), 6);
        assert_eq!(table.clear(), 5);
        assert_eq!(Rc::strong_count(&marker), 1);
        assert!(handles.iter().all(|h| table.get(*h).is_err()));
        table.insert(Rc::clone(&marker)).unwrap();
        assert_eq!(table.len(), 1);
        assert_eq!(table.new_epoch(), 1);
        assert_eq!(Rc::strong_count(&marker), 1);
    }
}
