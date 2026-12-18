// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Kept`]: the handles `se_get` and `se_call` keep past a call, and those they kept that are
//! gone (released, refused as stale, or from before a lost connection), so a gone handle is
//! answered "read it again" rather than "unknown".

use se_com::automation::Handle;

use crate::backend::generic::{HandleText, MAX_KEPT_HANDLES};

/// How many gone handles are remembered; older ones are then answered as unknown.
pub(in crate::backend::com) const MAX_GONE_HANDLES: usize = 256;

/// What a handle text names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::backend::com) enum Lookup {
    /// A handle the generic tools keep.
    Live(Handle),
    /// A handle they kept that is gone.
    Gone,
    /// Anything else.
    Unknown,
}

/// The kept handles and the gone ones.
#[derive(Debug, Default)]
pub(in crate::backend::com) struct Kept {
    live: Vec<Handle>,
    gone: Vec<Handle>,
}

impl Kept {
    /// What `text` names.
    pub(in crate::backend::com) fn lookup(&self, text: &HandleText) -> Lookup {
        let Ok(handle) = text.as_str().parse::<Handle>() else {
            return Lookup::Unknown;
        };
        if self.live.contains(&handle) {
            Lookup::Live(handle)
        } else if self.gone.contains(&handle) {
            Lookup::Gone
        } else {
            Lookup::Unknown
        }
    }

    /// How many handles are kept.
    pub(in crate::backend::com) fn len(&self) -> usize {
        self.live.len()
    }

    /// How many more handles fit.
    pub(in crate::backend::com) fn room(&self) -> usize {
        MAX_KEPT_HANDLES.saturating_sub(self.live.len())
    }

    /// Keeps `handle`; the caller checked [`Kept::room`].
    pub(in crate::backend::com) fn add(&mut self, handle: Handle) {
        if !self.live.contains(&handle) {
            self.live.push(handle);
        }
    }

    /// Notes that `handle` is gone: no longer kept, answered "read it again".
    pub(in crate::backend::com) fn mark_gone(&mut self, handle: Handle) {
        self.live.retain(|h| *h != handle);
        if !self.gone.contains(&handle) {
            self.gone.push(handle);
        }
        let over = self.gone.len().saturating_sub(MAX_GONE_HANDLES);
        self.gone.drain(..over);
    }

    /// Every kept handle, now gone (the caller releases them).
    pub(in crate::backend::com) fn take_all(&mut self) -> Vec<Handle> {
        let all = self.live.clone();
        for handle in &all {
            self.mark_gone(*handle);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handle(slot: usize) -> Handle {
        format!("obj-1-1-{slot}-1").parse().unwrap()
    }

    fn text(slot: usize) -> HandleText {
        HandleText::parse(&format!("obj-1-1-{slot}-1")).unwrap()
    }

    #[test]
    fn kept_handles_turn_gone_and_old_gone_ones_unknown() {
        let mut kept = Kept::default();
        kept.add(handle(1));
        kept.add(handle(1));
        kept.add(handle(2));
        assert_eq!((kept.len(), kept.room()), (2, MAX_KEPT_HANDLES - 2));
        assert_eq!(kept.lookup(&text(1)), Lookup::Live(handle(1)));
        assert_eq!(kept.lookup(&text(3)), Lookup::Unknown);
        kept.mark_gone(handle(1));
        assert_eq!(kept.lookup(&text(1)), Lookup::Gone);
        assert_eq!(kept.take_all(), [handle(2)]);
        assert_eq!((kept.len(), kept.lookup(&text(2))), (0, Lookup::Gone));
        for slot in 10..10 + MAX_GONE_HANDLES {
            kept.mark_gone(handle(slot));
        }
        assert_eq!(kept.lookup(&text(1)), Lookup::Unknown, "the oldest is forgotten");
        assert_eq!(kept.lookup(&text(10)), Lookup::Gone);
    }
}
