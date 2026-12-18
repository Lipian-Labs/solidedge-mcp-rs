// SPDX-License-Identifier: MIT OR Apache-2.0
//! Solid Edge's question dialogs (`Application.DisplayAlerts`) around every write
//! (`docs/plan.md`, decision 20).
//!
//! With alerts off Solid Edge asks nothing: opening a sub-assembly does not ask whether to open
//! its parent, but a save onto an existing file also overwrites it silently. So alerts may be off
//! only inside one call that asked for it with `alerts: "off"`, and they are on again when that
//! call ends, on every path. At the start and at the end of every write call the server reads
//! `DisplayAlerts` and turns it on when it is off, saying so in the answer, so a failed call, a
//! timeout or a crash of an earlier server cannot leave it off past the next call.
//!
//! - `guard`: the `alerts` argument and the decisions, as plain functions (no COM, no async).
//! - `window`: what talks to Solid Edge: reads, restores, the span of a call with alerts off,
//!   whose blocking task restores also when the call is dropped, and the turns of the calls.
//! - `wrap`: the handler wrapper the tool router gets for every write tool.
//! - `text`: every sentence, the `se_status` line and the warning on stderr.

mod guard;
mod text;
mod window;
mod wrap;

pub use guard::AlertsArg;
pub(crate) use text::{status_line, warn};
pub(crate) use window::{AlertsState, restore_on_exit};
pub(crate) use wrap::guard_writes;
