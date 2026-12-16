// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp`: the MCP server for the Solid Edge automation API, over stdio.
//!
//! The binary is thin ([`cli::run`]); the modules are public so the integration tests can drive
//! them directly.
//!
//! - [`cli`]: the command line (`index build`, `index stats`, `serve`) and exit codes.
//! - [`index_build`]: building the index from type libraries or IDL files, plus optional help.
//! - [`paths`]: where the index, the installation and the help folder are.
//! - [`server`]: the MCP server and its five read-only lookup tools.
//! - [`render`]: typed query results to compact text for a model.
//! - [`output`]: the only writer to stdout and stderr.
#![forbid(unsafe_code)]

pub mod cli;
pub mod index_build;
pub mod output;
pub mod paths;
pub mod render;
pub mod server;
