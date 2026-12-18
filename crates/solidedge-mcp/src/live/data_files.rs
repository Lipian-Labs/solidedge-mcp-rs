// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_data_files` (issue #103, read-only, every mode): whether the files Solid Edge reads are
//! where its settings say, on the local disk, readable and complete. Its arguments, the two
//! phases of the answer and their text.
//!
//! 1. On the backend's turn ([`read`]): the configured locations and the material libraries
//!    from Solid Edge, and whether each path is on the local disk or on another computer.
//! 2. Off the backend ([`answer`]): every look at the disk (a path's state, the hole database
//!    folder's names, each workbook) runs on tokio's blocking pool under one deadline
//!    ([`PROBE_TIMEOUT`]), so a share that does not answer cannot hang the tool; what did not
//!    answer in time is reported as "timed out" (its blocking task is left to finish alone).
//!
//! Nothing is changed anywhere: files are only opened for reading. Repairing a file is out of
//! scope; the answer says what is wrong and where.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;

use crate::backend::data_files::files::{DataFs, DiskFs};
use crate::backend::data_files::place::{DriveTypes, Place, SystemDrives, place_of};
use crate::backend::data_files::{DataFilesRead, DataFilesRequest, LocationSet, LocationValue};
use crate::backend::{Backend, BackendError};

mod findings;
mod probe;
mod text;

/// Findings listed in full: default and maximum.
pub const FINDING_LIMIT: (usize, usize) = (50, 200);
/// The longest all looks at the disk of one call may take together.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// The most workbooks of the hole database folder read in one call; the rest are counted.
pub const MAX_WORKBOOKS: usize = 50;

/// What `se_data_files` checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataCheck {
    /// The configured locations.
    Locations,
    /// The hole database workbooks.
    Holes,
    /// The material libraries.
    Materials,
    /// All three.
    #[default]
    All,
}

/// Input of `se_data_files`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DataFilesArgs {
    /// What to check: "locations", "holes", "materials" or "all" (the default).
    pub check: Option<DataCheck>,
    /// How many findings to list in full (default 50, at most 200); the total is always given.
    #[schemars(range(min = 1, max = 200))]
    pub limit: Option<u32>,
}

/// One call's choices, from its arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// What to check.
    pub check: DataCheck,
    /// How many findings to list in full.
    pub limit: usize,
}

impl Plan {
    /// The plan of `args`: `check` defaults to all, `limit` to 50 and is held to 1..=200.
    #[must_use]
    pub fn new(args: &DataFilesArgs) -> Self {
        let (default, max) = FINDING_LIMIT;
        let limit =
            args.limit.map_or(default, |n| usize::try_from(n).unwrap_or(max)).clamp(1, max);
        Self { check: args.check.unwrap_or_default(), limit }
    }

    /// Whether the locations section is shown.
    #[must_use]
    pub fn locations(self) -> bool {
        matches!(self.check, DataCheck::Locations | DataCheck::All)
    }

    /// Whether the hole database is checked.
    #[must_use]
    pub fn holes(self) -> bool {
        matches!(self.check, DataCheck::Holes | DataCheck::All)
    }

    /// Whether the material libraries are read.
    #[must_use]
    pub fn materials(self) -> bool {
        matches!(self.check, DataCheck::Materials | DataCheck::All)
    }

    /// What Solid Edge is asked.
    #[must_use]
    pub fn request(self) -> DataFilesRequest {
        let locations = match (self.locations(), self.holes()) {
            (true, _) => LocationSet::All,
            (false, true) => LocationSet::HoleFolder,
            (false, false) => LocationSet::None,
        };
        DataFilesRequest { locations, materials: self.materials() }
    }
}

/// The disk the answer looks at: its file system, its drive types and the deadline of all
/// looks together. Tests pass fakes and a short deadline.
#[derive(Clone)]
pub struct Disk {
    /// The file system.
    pub files: Arc<dyn DataFs>,
    /// The drive types.
    pub drives: Arc<dyn DriveTypes>,
    /// How long all looks of one call may take together.
    pub timeout: Duration,
}

impl Disk {
    /// The real disk with [`PROBE_TIMEOUT`].
    #[must_use]
    pub fn system() -> Self {
        Self { files: Arc::new(DiskFs), drives: Arc::new(SystemDrives), timeout: PROBE_TIMEOUT }
    }
}

impl fmt::Debug for Disk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Disk").field("timeout", &self.timeout).finish_non_exhaustive()
    }
}

/// What Solid Edge answered, with where each location's path is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Gathered {
    /// The answer.
    pub read: DataFilesRead,
    /// Where the path of each of `read.locations` is, `None` for one with no path.
    pub places: Vec<Option<Place>>,
}

/// Phase one, on the backend's turn: read what `request` asks from Solid Edge and tell where
/// each path is.
///
/// # Errors
///
/// The backend's error (not running, busy, ...).
pub fn read(
    backend: &dyn Backend,
    request: &DataFilesRequest,
    drives: &dyn DriveTypes,
) -> Result<Gathered, BackendError> {
    let read = backend.data_files(request)?;
    let places = read
        .locations
        .iter()
        .map(|location| match &location.value {
            LocationValue::Path(path) => Some(place_of(path, drives)),
            LocationValue::NotSet | LocationValue::Refused(_) => None,
        })
        .collect();
    Ok(Gathered { read, places })
}

/// Phase two: look at the disk under one deadline, then the answer's text.
pub async fn answer(gathered: Gathered, plan: Plan, disk: &Disk) -> String {
    let probed = probe::probe(&gathered, plan, disk).await;
    text::render(&probed, gathered.read.materials.as_ref(), plan)
}

#[cfg(test)]
mod tests;
