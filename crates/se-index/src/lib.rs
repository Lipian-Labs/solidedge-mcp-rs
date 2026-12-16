// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se-index`: the Solid Edge API index (phase 1 in `docs/plan.md`).
//!
//! It will hold the IDL parser, the help-page extractor, the sample-code reader and the SQLite
//! full-text database they fill, plus the queries behind the `se_api_*` lookup tools. The index is
//! built on the user's machine from their own copy of the Solid Edge SDK and is never committed or
//! redistributed.
//!
//! - [`idl`]: parses the SDK's IDL files into typed libraries, interfaces, members and enums.
#![forbid(unsafe_code)]

pub mod idl;
