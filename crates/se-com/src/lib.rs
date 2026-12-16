// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se-com`: late-bound COM access to a running Solid Edge (phase 2 in `docs/plan.md`).
//!
//! It will hold the single-threaded-apartment worker thread that attaches to the running
//! `SolidEdge.Application`, get/call/put by member name through `IDispatch`, the handle table, the
//! busy-retry message filter, per-call timeouts and the modal-dialog probe. COM exists on Windows
//! only, so on every other platform this crate is empty and still compiles. Nothing is implemented
//! yet.
//
// COM interop needs `unsafe`. It is denied for the whole crate; each COM module that needs it will
// opt in with `#[allow(unsafe_code)]` on that module and a `// SAFETY:` comment on every unsafe
// block saying why it holds.
#![deny(unsafe_code)]
