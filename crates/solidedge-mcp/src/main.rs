// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp`: the MCP server binary (stdio transport).
//!
//! It will hold the command line (`index build`, `index stats`, `serve`), the MCP tool
//! definitions and the permission modes (`SE_MCP_MODE`), wiring `se-index` and `se-com` together.
//! Nothing is implemented yet: it says so on stderr and exits with a failure code.
#![forbid(unsafe_code)]

use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    // stderr, never stdout: on a stdio MCP server stdout carries the protocol. A failed write to
    // stderr leaves nothing better to report it on, so it is ignored.
    let _ = writeln!(std::io::stderr(), "solidedge-mcp: not implemented yet (see docs/plan.md)");
    ExitCode::FAILURE
}
