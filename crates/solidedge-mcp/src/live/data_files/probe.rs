// SPDX-License-Identifier: MIT OR Apache-2.0
//! Phase two of `se_data_files`: every look at the disk, each on tokio's blocking pool, all under
//! one deadline. The location paths are looked at together; then the hole database folder is
//! listed and its workbooks are read and checked, each in a task of its own. A task that has not
//! answered at the deadline is reported as timed out and left to finish alone (a blocking task
//! cannot be stopped), so the tool always answers.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, timeout_at};

use super::{Disk, Gathered, MAX_WORKBOOKS, Plan};
use crate::backend::data_files::files::{DataFs, Found};
use crate::backend::data_files::holes::{HoleFinding, check_workbook, workbook_names};
use crate::backend::data_files::locations::HOLE_DATABASE_FOLDER;
use crate::backend::data_files::place::Place;
use crate::backend::data_files::{LocationRead, LocationValue};

/// The state of one location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum State {
    /// Solid Edge names no path.
    NotSet,
    /// Solid Edge refused the read; the reason.
    Refused(String),
    /// There and readable.
    Readable,
    /// Not there.
    Missing,
    /// There but not readable; the reason.
    NotReadable(String),
    /// The look did not answer by the deadline.
    TimedOut,
}

/// One location as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LocationLine {
    /// What it names.
    pub(super) label: &'static str,
    /// Its constant.
    pub(super) constant: i64,
    /// Its path, when set.
    pub(super) path: Option<String>,
    /// Where the path is.
    pub(super) place: Option<Place>,
    /// What the look found.
    pub(super) state: State,
}

/// What became of one workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BookOutcome {
    /// Read and checked; its findings.
    Checked(Vec<HoleFinding>),
    /// It could not be read; the reason.
    Unreadable(String),
    /// The read did not answer by the deadline.
    TimedOut,
}

/// One workbook of the hole database folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BookRead {
    /// Its file name.
    pub(super) name: String,
    /// What became of it.
    pub(super) outcome: BookOutcome,
}

/// The workbooks of the hole database folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Books {
    /// The folder was not listed: it is not set, missing, unreadable or timed out (its line
    /// says which).
    NotListed,
    /// Listing it failed; the reason.
    ListFailed(String),
    /// Listing it did not answer by the deadline.
    ListTimedOut,
    /// The workbooks read, and how many more were not read ([`MAX_WORKBOOKS`]).
    Listed {
        /// Each workbook read, sorted by name.
        books: Vec<BookRead>,
        /// How many were left out.
        more: usize,
    },
}

/// Everything phase two found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Probed {
    /// The locations read, in order.
    pub(super) locations: Vec<LocationLine>,
    /// The hole database folder's workbooks, when the holes are checked.
    pub(super) books: Option<Books>,
    /// The deadline the looks had, for "did not answer within".
    pub(super) timeout: Duration,
}

/// How one task ended by the deadline.
enum Settled<T> {
    Done(T),
    Stopped(String),
    TimedOut,
}

/// The disk of one call and the deadline of all its looks.
#[derive(Clone, Copy)]
struct Looks<'a> {
    disk: &'a Disk,
    deadline: Instant,
}

impl Looks<'_> {
    /// Run `look` on the blocking pool with the call's file system, and wait for it until the
    /// deadline.
    async fn run<T: Send + 'static>(
        self,
        look: impl FnOnce(&dyn DataFs) -> T + Send + 'static,
    ) -> Settled<T> {
        let files = Arc::clone(&self.disk.files);
        settle(spawn_blocking(move || look(files.as_ref())), self.deadline).await
    }

    /// Start `look` on the blocking pool now; [`settle`] waits for it.
    fn start<T: Send + 'static>(
        self,
        look: impl FnOnce(&dyn DataFs) -> T + Send + 'static,
    ) -> JoinHandle<T> {
        let files = Arc::clone(&self.disk.files);
        spawn_blocking(move || look(files.as_ref()))
    }
}

/// Wait for `task` until `deadline`.
async fn settle<T>(task: JoinHandle<T>, deadline: Instant) -> Settled<T> {
    match timeout_at(deadline, task).await {
        Ok(Ok(value)) => Settled::Done(value),
        Ok(Err(error)) => Settled::Stopped(format!("the check stopped: {error}")),
        Err(_) => Settled::TimedOut,
    }
}

/// The state of a location from its look.
fn state_of(found: Settled<Found>) -> State {
    match found {
        Settled::Done(Found::Readable) => State::Readable,
        Settled::Done(Found::Missing) => State::Missing,
        Settled::Done(Found::NotReadable(reason)) | Settled::Stopped(reason) => {
            State::NotReadable(reason)
        }
        Settled::TimedOut => State::TimedOut,
    }
}

/// The path of `location`, when Solid Edge named one.
fn path_of(location: &LocationRead) -> Option<String> {
    match &location.value {
        LocationValue::Path(path) => Some(path.clone()),
        LocationValue::NotSet | LocationValue::Refused(_) => None,
    }
}

/// Look at every location's path at once, and wait for each until the deadline.
async fn probe_locations(gathered: &Gathered, looks: Looks<'_>) -> Vec<LocationLine> {
    let tasks: Vec<Option<JoinHandle<Found>>> = gathered
        .read
        .locations
        .iter()
        .map(|location| {
            let path = PathBuf::from(path_of(location)?);
            Some(looks.start(move |files| files.probe(&path)))
        })
        .collect();
    let mut lines = Vec::with_capacity(tasks.len());
    for (at, (location, task)) in gathered.read.locations.iter().zip(tasks).enumerate() {
        let state = match (&location.value, task) {
            (LocationValue::Refused(reason), _) => State::Refused(reason.clone()),
            (_, Some(task)) => state_of(settle(task, looks.deadline).await),
            (_, None) => State::NotSet,
        };
        lines.push(LocationLine {
            label: location.location.label,
            constant: location.location.constant,
            path: path_of(location),
            place: gathered.places.get(at).copied().flatten(),
            state,
        });
    }
    lines
}

/// Read and check one workbook.
fn check_book(files: &dyn DataFs, path: &Path) -> BookOutcome {
    match files.workbook(path) {
        Ok(book) => BookOutcome::Checked(check_workbook(&book)),
        Err(reason) => BookOutcome::Unreadable(reason),
    }
}

/// Read and check the first [`MAX_WORKBOOKS`] workbooks among `names` in `folder`, each in a
/// task of its own, and wait for each until the deadline.
async fn read_books(looks: Looks<'_>, folder: &Path, names: &[String]) -> Books {
    let workbooks = workbook_names(names);
    let more = workbooks.len().saturating_sub(MAX_WORKBOOKS);
    let tasks: Vec<(String, JoinHandle<BookOutcome>)> = workbooks
        .into_iter()
        .take(MAX_WORKBOOKS)
        .map(|name| {
            let path = folder.join(&name);
            (name, looks.start(move |files| check_book(files, &path)))
        })
        .collect();
    let mut books = Vec::with_capacity(tasks.len());
    for (name, task) in tasks {
        let outcome = match settle(task, looks.deadline).await {
            Settled::Done(outcome) => outcome,
            Settled::Stopped(reason) => BookOutcome::Unreadable(reason),
            Settled::TimedOut => BookOutcome::TimedOut,
        };
        books.push(BookRead { name, outcome });
    }
    Books::Listed { books, more }
}

/// List the hole database folder of `line` (when it is readable) and check its workbooks.
async fn probe_books(looks: Looks<'_>, line: Option<&LocationLine>) -> Books {
    let Some(LocationLine { path: Some(path), state: State::Readable, .. }) = line else {
        return Books::NotListed;
    };
    let folder = PathBuf::from(path);
    let listed = folder.clone();
    match looks.run(move |files| files.file_names(&listed)).await {
        Settled::Done(Ok(names)) => read_books(looks, &folder, &names).await,
        Settled::Done(Err(error)) => Books::ListFailed(error.to_string()),
        Settled::Stopped(reason) => Books::ListFailed(reason),
        Settled::TimedOut => Books::ListTimedOut,
    }
}

/// Phase two: every look at the disk `plan` needs, under one deadline of `disk.timeout`.
pub(super) async fn probe(gathered: &Gathered, plan: Plan, disk: &Disk) -> Probed {
    // A timeout too large to add (never one of this crate's) ends the looks at once.
    let now = Instant::now();
    let deadline = now.checked_add(disk.timeout).unwrap_or(now);
    let looks = Looks { disk, deadline };
    let locations = probe_locations(gathered, looks).await;
    let books = if plan.holes() {
        let folder = locations.iter().find(|l| l.constant == HOLE_DATABASE_FOLDER);
        Some(probe_books(looks, folder).await)
    } else {
        None
    };
    Probed { locations, books, timeout: disk.timeout }
}
