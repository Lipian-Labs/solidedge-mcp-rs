// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_data_files`: where Solid Edge keeps the files it reads at start-up and
//! while it works (option files, templates, the material table, the hole database), as
//! [`Backend::data_files`](super::Backend::data_files) takes and returns them, and the pure checks
//! made on them. The COM side is `com/data_files.rs`; the tool's text is in
//! `crate::live::data_files`.
//!
//! - [`locations`]: the settings read with `Application.GetGlobalParameter`, a closed list. The
//!   system information setting (46) holds user, company and computer names and is never read.
//! - [`place`]: whether a path is on the local disk or on another computer (a UNC path, or a
//!   drive letter Windows reports as remote), behind [`place::DriveTypes`].
//! - [`files`]: what the tool asks of the file system, behind [`files::DataFs`]: whether a path
//!   is there and readable, the names in a folder, one workbook read into a [`workbook::Workbook`].
//! - [`holes`]: the checks of one hole database workbook against the layout in [`layout`].
//! - [`materials`]: the material libraries as Solid Edge answers them (the files are binary, so
//!   they are read through Solid Edge, not from disk).
//!
//! Nothing here writes anything, anywhere.

pub mod files;
pub mod holes;
pub mod layout;
pub mod locations;
pub mod materials;
pub mod place;
pub mod workbook;
mod xlsx;

pub use locations::{LOCATIONS, Location, LocationRead, LocationSet, LocationValue};
pub use materials::{LibraryRead, MaterialLibrary, MaterialsRead};

/// What [`Backend::data_files`](super::Backend::data_files) reads from Solid Edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataFilesRequest {
    /// Which configured locations to read.
    pub locations: LocationSet,
    /// Whether to read the material libraries.
    pub materials: bool,
}

/// What Solid Edge answered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataFilesRead {
    /// The locations asked for, in the order of [`LOCATIONS`].
    pub locations: Vec<LocationRead>,
    /// The material libraries, when asked for.
    pub materials: Option<MaterialsRead>,
}

#[cfg(test)]
mod tests;
