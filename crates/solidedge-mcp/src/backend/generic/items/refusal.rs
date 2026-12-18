// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`ItemsRefusal`]: every reason `se_items` lists nothing, each with a hand-written sentence
//! ([`fmt::Display`]) that says what to do instead.

use std::fmt;

use super::super::{GenericRefusal, MAX_KEPT_HANDLES, ObjectType};

/// Why `se_items` listed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemsRefusal {
    /// A refusal the generic tools share: a handle not kept or gone, no active document, a
    /// target with no type information, an index that cannot be read, a refusal of Solid Edge
    /// for `Count` (boxed to keep the refusal small).
    Generic(Box<GenericRefusal>),
    /// The index gives the type no `Count` and `Item` that list it; nothing was sent.
    NotACollection(ObjectType),
    /// `start` is past the last item; only `Count` was read.
    StartBeyond {
        /// The `start` asked.
        start: usize,
        /// What `Count` answered.
        count: usize,
    },
    /// With `keep`, `limit` items do not fit beside the handles kept; nothing was sent.
    NoRoom {
        /// How many more handles fit.
        room: usize,
        /// The `limit` asked.
        limit: usize,
    },
}

/// "1 item" or "N items".
fn items(n: usize) -> String {
    if n == 1 { "1 item".to_owned() } else { format!("{n} items") }
}

fn not_a_collection(object: &ObjectType) -> String {
    format!(
        "{object} is not a collection the index knows (no Count and Item); nothing was sent. \
         se_api_type with name \"{}\" and library \"{}\" lists its members.",
        object.name, object.library
    )
}

fn start_beyond(start: usize, count: usize) -> String {
    if count == 0 {
        return format!(
            "`start` is {start}, but the collection is empty; start 1 lists it (no items)."
        );
    }
    format!(
        "`start` is {start}, but the collection holds {}; give a start from 1 to {count}.",
        items(count)
    )
}

fn no_room(room: usize, limit: usize) -> String {
    if room == 0 {
        return format!(
            "With `keep`, each listed item is kept as a handle, but all {MAX_KEPT_HANDLES} \
             handles are in use; nothing was sent. Call se_release first, or list without \
             `keep`."
        );
    }
    format!(
        "With `keep`, each listed item is kept as a handle, and only {room} more fit ({} of \
         {MAX_KEPT_HANDLES} in use), so `limit` {limit} does not fit; nothing was sent. Give \
         `limit` {room} or less, or call se_release first.",
        MAX_KEPT_HANDLES.saturating_sub(room)
    )
}

impl fmt::Display for ItemsRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Generic(refusal) => write!(f, "{refusal}"),
            Self::NotACollection(object) => f.write_str(&not_a_collection(object)),
            Self::StartBeyond { start, count } => f.write_str(&start_beyond(*start, *count)),
            Self::NoRoom { room, limit } => f.write_str(&no_room(*room, *limit)),
        }
    }
}
