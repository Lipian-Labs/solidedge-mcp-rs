// SPDX-License-Identifier: MIT OR Apache-2.0
//! The audit log of every write (`docs/plan.md`, decision 15).
//!
//! Each call of a tool that is not annotated read-only writes two JSON Lines to a local file: a
//! `start` line, written and flushed before the tool does anything, and an `end` line with how
//! the call ended. A call whose start line cannot be written is refused. Plain file and JSON
//! code: no COM, no backend.
//!
//! - `target`: where the log goes ([`AuditSetting`], `SE_MCP_AUDIT`, the per-user default).
//! - `record`: one line, the arguments in short, how a call ended.
//! - `time`: the UTC timestamp and month, with no time-zone crate.
//! - `writer`: the files by month with the size cap, and the call numbering.
//! - `wrap`: the handler wrapper the tool router gets for every write tool.

mod record;
mod target;
mod time;
mod wrap;
mod writer;

pub use record::{APPLY_GATED_TOOLS, DRY_RUN_TOOLS};
pub use target::{
    AUDIT_DIR_NAME, AUDIT_ENV, AuditFolder, AuditSetting, MAX_FILE_BYTES, NoAuditFolder,
};
pub(crate) use wrap::{audit_writes, is_audited};
