// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se-com`: COM access to Solid Edge.
//!
//! - [`typelib`] (Windows only): reads the automation API from the type libraries installed with
//!   Solid Edge into the [`se_index::idl`] model. It is the primary source of API signatures for
//!   the index and needs nothing but an installation.
//! - [`automation`] (Windows only): drives a running Solid Edge late-bound through `IDispatch`
//!   from one dedicated single-threaded-apartment worker thread that owns every COM object. It
//!   attaches with `GetActiveObject` and never launches anything; get, call and put by member
//!   name; a typed [`automation::Value`] model; an epoch-tagged handle table; a timeout per
//!   request, with a busy rule for calls that cannot be abandoned; one typed error,
//!   [`automation::AutomationError`]. By-reference arguments, multi-dimensional arrays and
//!   records are refused as unsupported until phase 4. Threading rule: only plain values and
//!   handles cross threads; see the module docs.
//!
//! Phase 2 in `docs/plan.md` adds on top of the worker: the busy-retry message filter (a seam is
//! left in the worker), the modal-dialog probe and the read-only tools. COM exists on Windows
//! only, so on every other platform this crate is empty and still compiles.
//
// COM interop needs `unsafe`. It is denied for the whole crate; each COM module that needs it opts
// in with `#[allow(unsafe_code)]` on that module and a `// SAFETY:` comment on every unsafe block
// saying why it holds.
#![deny(unsafe_code)]

#[cfg(windows)]
pub mod automation;
#[cfg(windows)]
pub mod typelib;
