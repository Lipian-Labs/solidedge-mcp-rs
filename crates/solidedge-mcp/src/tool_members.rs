// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp tool-members`: per modeling tool and per API type it drives, how many members
//! of that type the tool uses itself, offers as a tool option, leaves out as not applicable, or
//! does not list yet (issue #108).
//!
//! Each tool has a hand-written manifest ([`ToolManifest`]); the members of each type come from
//! the API index, so a member the manifest does not list counts as missing, and a member the
//! manifest lists that the index does not have fails the command. Adding a tool is adding one
//! file under `manifest/` and one entry in [`TOOLS`].
//!
//! - [`ToolManifest`], [`TypeManifest`], [`Mark`]: the manifests, and [`TOOLS`].
//! - [`scan()`]: reads each manifest type's members from the index into a [`Scan`].
//! - [`render`]: the scan as Markdown, counts only unless the missing names are asked for.
//! - [`run`]: the command line: find the index, scan it, write the report.

mod command;
mod manifest;
mod report;
mod scan;

/// Checks a manifest against the tool's source (test code only).
#[cfg(test)]
mod source;

pub use command::{ToolMembersArgs, run, run_with};
pub use manifest::{Mark, TOOLS, ToolManifest, TypeManifest};
pub use report::render;
pub use scan::{Flaw, Problem, Scan, ToolCounts, TypeCounts, judge, scan};
