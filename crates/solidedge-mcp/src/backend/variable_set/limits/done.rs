// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the limit step of `se_variable_set` found and did: an entry's limit as read, why a
//! limit or a value was not sent, how the limit asked went, and the entries a limit held back.

use super::Limit;

/// An entry's limit as read.
#[derive(Debug, Clone, PartialEq)]
pub enum LimitState {
    /// It has none.
    NoLimit,
    /// It has this one.
    Limited(Limit),
    /// Not answered: the entry has no limit members (a named dimension), or a read was
    /// refused.
    Unread,
}

/// Why a limit was not put, or a value not sent; found by this server.
#[derive(Debug, Clone, PartialEq)]
pub enum LimitBlock {
    /// The value (database units) is outside the entry's present limit, and Solid Edge would
    /// keep the old value with no error.
    Outside {
        /// The value asked.
        value: f64,
        /// The present limit.
        limit: Limit,
    },
    /// The limit asked does not hold the entry's value (database units).
    WouldNotHold {
        /// The entry's value.
        value: f64,
    },
    /// The entry's value could not be read, so whether the limit holds it is not known.
    ValueUnread,
    /// The entry does not answer what limit it has (a named dimension has no limit members),
    /// so none is put.
    Unreadable,
    /// Solid Edge refused to remove the old limit before the change; in words.
    NotCleared(String),
}

/// How the limit asked went, after the value or formula step.
#[derive(Debug, Clone, PartialEq)]
pub enum LimitPut {
    /// Sent; what Solid Edge refused, in words, when it did.
    Sent {
        /// The refusal.
        refused: Option<String>,
    },
    /// Not sent: the check after the change found this.
    NotSent(LimitBlock),
    /// The entry was not found again after the change.
    NotFound,
}

/// The limit step: what was done for the limit asked, and the limit read back.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitDone {
    /// What was done for the limit asked; `None` when none was asked.
    pub put: Option<LimitPut>,
    /// The limit read back afterwards.
    pub after: LimitState,
    /// Whether the entry's old limit was removed before the value or formula step, so that it
    /// could not hold the new one back.
    pub cleared_first: bool,
}

/// An entry whose limit held it back after the change: its formula gives a value outside the
/// limit, and it keeps its last good value.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldBack {
    /// Its name.
    pub name: String,
    /// The value it keeps (database units).
    pub value: f64,
    /// The value its limit refused.
    pub refused: f64,
    /// Its units type.
    pub units: Option<i64>,
}
