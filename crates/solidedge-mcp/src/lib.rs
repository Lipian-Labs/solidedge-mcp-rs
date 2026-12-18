// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp`: the MCP server for the Solid Edge automation API, over stdio.
//!
//! The binary is thin ([`cli::run`]); the modules are public so the integration tests can drive
//! them directly.
//!
//! - [`alerts`]: Solid Edge's question dialogs, off for one call only and always turned back on.
//! - [`audit`]: the audit log of every call of a tool that is not read-only.
//! - [`backend`]: the interface to Solid Edge the live tools use, and its COM implementation.
//! - [`cli`]: the command line (`index build`, `index stats`, `sdk status`, `sdk install`,
//!   `coverage`, `tool-members`, `update check`, `update install`, `serve`) and exit codes.
//! - [`coverage`]: the counts-only report of how much of the API `se_get` and `se_call` reach.
//! - [`index_build`]: building the index from type libraries or IDL files, plus the optional SDK.
//! - [`live`]: the live tools' text and document-name rules.
//! - [`mode`]: the permission mode (`SE_MCP_MODE`).
//! - [`paths`]: where the index, the installation, the SDK and the help cache are.
//! - [`sdk`]: the SDK's status and setup, worded for the command line and the tools.
//! - [`tool_members`]: the report of the members of the API types each modeling tool drives.
//! - [`server`]: the MCP server: five read-only lookup tools, two SDK tools and five read-only
//!   live tools.
//! - [`render`]: typed query results to compact text for a model.
//! - [`update`]: the update check and install, and `se_update_status`.
//! - [`output`]: the only writer to stdout and stderr.
#![forbid(unsafe_code)]

// The project is Windows only (`docs/plan.md`, "Windows only"): Solid Edge runs nowhere else.
#[cfg(not(windows))]
compile_error!("solidedge-mcp supports Windows only, like Solid Edge");

pub mod alerts;
pub mod audit;
pub mod backend;
pub mod cli;
pub mod coverage;
pub mod index_build;
pub mod live;
pub mod mode;
pub mod output;
pub mod paths;
pub mod render;
pub mod sdk;
pub mod server;
pub mod tool_members;
pub mod update;

/// A scratch folder for one test, removed when the test ends (test code only).
#[cfg(test)]
pub(crate) mod scratch;
