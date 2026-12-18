// SPDX-License-Identifier: MIT OR Apache-2.0
//! Update check and install (issue #47, `docs/plan.md` decision 23): `solidedge-mcp update
//! check`, `solidedge-mcp update install` and the read-only tool `se_update_status`.
//!
//! A check is made only when one of these is asked, never in the background and never when
//! `serve` starts; only `update install`, run by the user, installs, and the server never does.
//! The package is checked against the release's `.sha256` (integrity, not authorship: it is not
//! code-signed). `SE_MCP_UPDATE_CHECK=off` switches every check off.
//!
//! Pure parts:
//! - `version`: `X.Y.Z` and the tag `vX.Y.Z`, compared as three numbers.
//! - `feed`: the feed document into the release's tag and assets; the asset names.
//! - `origin`: URL origins, the download allow-list and redirect targets.
//! - `settings`: the off switch and the feed override.
//! - `verify`: the `.sha256` file and the package check.
//!
//! I/O, each behind a trait or a folder so tests replace it:
//! - `http`: the two GETs (the `Fetch` trait), with timeouts, byte caps and checked redirects.
//! - `download`: the run's folder, the two assets, download and verify.
//! - `install`: the scope, `msiexec.exe` and starting it (the `Runner` trait).
//! - `check`: one check against the feed.
//! - `command`: the two commands ([`run`]); `status`: the tool's answer ([`UpdateStatus`]),
//!   kept for an hour.

mod check;
mod command;
mod download;
mod feed;
mod http;
mod install;
mod origin;
mod settings;
mod status;
mod verify;
mod version;

/// Fakes of the network and of Windows Installer (test code only).
#[cfg(test)]
mod testing;

pub use command::{UpdateAction, UpdateArgs, run};
pub use install::Scope;
pub use settings::{CHECK_ENV, FEED_ENV};
pub use status::{UpdateStatus, UpdateStatusArgs};
