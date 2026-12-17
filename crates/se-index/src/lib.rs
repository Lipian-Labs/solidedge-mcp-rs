// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se-index`: the Solid Edge API index (phase 1 in `docs/plan.md`).
//!
//! It holds the IDL parser, the help-page extractor, the sample-code reader and the SQLite
//! full-text database they fill, plus the queries behind the `se_api_*` lookup tools. The index is
//! built on the user's machine and never committed or redistributed: signatures come from the
//! installed Solid Edge type libraries (read by `se_com::typelib` into the [`idl`] model), and the
//! user's own SDK copy, when there is one, only adds help text, examples and guides. The IDL parser
//! serves cross-platform tests and is the oracle for the type-library reader.
//!
//! - [`idl`]: parses the SDK's IDL files into typed libraries, interfaces, members and enums.
//! - [`help`]: reads the SDK's extracted HTML help pages, table of contents and sample projects
//!   into typed data.
//! - [`db`]: builds the local SQLite index from those and answers the typed lookup queries.
//! - [`sdk`]: locates the optional Solid Edge SDK, reports which parts are there, sets it up from
//!   the archives a user downloaded and decompiles its help file for [`help`].
#![forbid(unsafe_code)]

// The project is Windows only (`docs/plan.md`, "Windows only"): Solid Edge runs nowhere else.
#[cfg(not(windows))]
compile_error!("se-index supports Windows only, like Solid Edge");

pub mod db;
pub mod help;
pub mod idl;
pub mod sdk;
