// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se-com`: COM access to Solid Edge.
//!
//! - [`typelib`] (Windows only): reads the automation API from the type libraries installed with
//!   Solid Edge into the [`se_index::idl`] model. It is the primary source of API signatures for
//!   the index and needs nothing but an installation.
//!
//! Phase 2 in `docs/plan.md` adds the single-threaded-apartment worker thread that attaches to the
//! running `SolidEdge.Application`, get/call/put by member name through `IDispatch`, the handle
//! table, the busy-retry message filter, per-call timeouts and the modal-dialog probe. COM exists
//! on Windows only, so on every other platform this crate is empty and still compiles.
//
// COM interop needs `unsafe`. It is denied for the whole crate; each COM module that needs it opts
// in with `#[allow(unsafe_code)]` on that module and a `// SAFETY:` comment on every unsafe block
// saying why it holds.
#![deny(unsafe_code)]

#[cfg(windows)]
pub mod automation;
#[cfg(windows)]
pub mod typelib;
