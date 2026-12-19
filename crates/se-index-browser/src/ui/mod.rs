// SPDX-License-Identifier: MIT OR Apache-2.0
//! The window: a search box, the table of types, the table of the chosen type's members and
//! the chosen member's parameters. See `README.md` in this folder.

mod browser;
mod detail;
mod members_table;
mod notice;
mod types_table;

pub use browser::Browser;
pub use notice::Notice;
