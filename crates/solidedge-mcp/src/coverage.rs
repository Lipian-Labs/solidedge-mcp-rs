// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp coverage`: how much of the API in the index the generic tools `se_get` and
//! `se_call` can reach, and why the rest is refused (issue #86, `docs/plan.md` phase 4), and how
//! many of the properties that can be written `se_set` writes (issue #91).
//!
//! Every member of every dispatchable type is judged by the functions the tools themselves run
//! ([`verdict()`]), so the report cannot drift from the tools. The report holds counts only: the
//! index carries Siemens-owned API text, and no type or member name is ever written.
//!
//! - [`verdict()`]: one member's [`Verdict`], from the signature check and the permission mode.
//! - [`set_verdict`]: one writable property's [`SetVerdict`], from `se_set`'s own checks.
//! - [`Tally`]: the counts, per verdict, per library and per mode.
//! - [`render`]: the tally as Markdown.
//! - [`scan()`]: reads the index into a tally.
//! - [`run`]: the command line: find the index, scan it, write the report.

mod command;
mod report;
mod scan;
mod set;
mod tally;
mod verdict;

/// Test helpers (test code only).
#[cfg(test)]
mod testing;

pub(crate) use command::open_index;
pub use command::{CoverageArgs, run};
pub use report::render;
pub(crate) use report::table;
pub use scan::scan;
pub use set::{SetCounts, SetReason, SetVerdict, set_verdict};
pub use tally::{Counts, ModeCounts, Provenance, Tally};
pub use verdict::{ParamReason, Refusal, Verdict, verdict};
