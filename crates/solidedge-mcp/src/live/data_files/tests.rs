// SPDX-License-Identifier: MIT OR Apache-2.0
//! Phase two of `se_data_files` and its text, on what Solid Edge would answer (built by hand)
//! and a fake disk: paths with scripted states, one that does not answer in time, a hole
//! database folder with workbooks in memory. Every name and path is invented.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::backend::data_files::files::Found;
use crate::backend::data_files::layout::{DATA_SHEETS, SHEETS};
use crate::backend::data_files::workbook::{Sheet, Workbook};
use crate::backend::data_files::{
    LOCATIONS, LibraryRead, LocationRead, MaterialLibrary, MaterialsRead,
};

/// How long the slow path takes to answer; the tests' deadline is shorter.
const SLOW: Duration = Duration::from_millis(600);
/// The tests' deadline.
const DEADLINE: Duration = Duration::from_millis(150);

/// A disk with scripted answers, by path text.
#[derive(Default)]
struct FakeFs {
    found: HashMap<String, Found>,
    /// Paths whose look takes [`SLOW`].
    slow: Vec<String>,
    names: HashMap<String, Vec<String>>,
    books: HashMap<String, Result<Workbook, String>>,
}

impl DataFs for FakeFs {
    fn probe(&self, path: &Path) -> Found {
        let key = path.to_string_lossy().into_owned();
        if self.slow.contains(&key) {
            std::thread::sleep(SLOW);
        }
        self.found.get(&key).cloned().unwrap_or(Found::Missing)
    }

    fn file_names(&self, folder: &Path) -> io::Result<Vec<String>> {
        let key = folder.to_string_lossy().into_owned();
        self.names.get(&key).cloned().ok_or_else(|| io::Error::other("invented listing failure"))
    }

    fn workbook(&self, path: &Path) -> Result<Workbook, String> {
        let key = path.to_string_lossy().into_owned();
        self.books.get(&key).cloned().unwrap_or_else(|| Err("not scripted".to_owned()))
    }
}

/// Drive N: is a network drive.
struct NetworkN;

impl DriveTypes for NetworkN {
    fn is_remote(&self, letter: char) -> bool {
        letter.eq_ignore_ascii_case(&'N')
    }
}

fn disk(fs: FakeFs) -> Disk {
    Disk { files: Arc::new(fs), drives: Arc::new(NetworkN), timeout: DEADLINE }
}

/// The location read of `constant` with `value`.
fn location(constant: i64, value: LocationValue) -> LocationRead {
    let location = *LOCATIONS.iter().find(|l| l.constant == constant).unwrap();
    LocationRead { location, value }
}

fn path(text: &str) -> LocationValue {
    LocationValue::Path(text.to_owned())
}

/// What phase one gives for `locations`, classified with drive N remote.
fn gathered(locations: Vec<LocationRead>, materials: Option<MaterialsRead>) -> Gathered {
    let places = locations
        .iter()
        .map(|l| match &l.value {
            LocationValue::Path(p) => Some(place_of(p, &NetworkN)),
            _ => None,
        })
        .collect();
    Gathered { read: DataFilesRead { locations, materials }, places }
}

fn plan(check: DataCheck, limit: Option<u32>) -> Plan {
    Plan::new(&DataFilesArgs { check: Some(check), limit })
}

#[test]
fn the_plan_bounds_the_limit_and_asks_only_what_is_checked() {
    for (asked, limit) in [(None, 50), (Some(0), 1), (Some(7), 7), (Some(500), 200)] {
        assert_eq!(Plan::new(&DataFilesArgs { check: None, limit: asked }).limit, limit);
    }
    assert_eq!(Plan::new(&DataFilesArgs::default()).check, DataCheck::All);
    for (check, locations, materials) in [
        (DataCheck::All, LocationSet::All, true),
        (DataCheck::Locations, LocationSet::All, false),
        (DataCheck::Holes, LocationSet::HoleFolder, false),
        (DataCheck::Materials, LocationSet::None, true),
    ] {
        assert_eq!(plan(check, None).request(), DataFilesRequest { locations, materials });
    }
}

#[tokio::test]
async fn locations_show_place_and_state_and_a_slow_share_times_out() {
    let mut fs = FakeFs::default();
    fs.found.insert("C:\\Data\\options.xml".into(), Found::Readable);
    fs.found.insert("N:\\Shared\\materials.mtl".into(), Found::NotReadable("denied".into()));
    fs.slow.push("\\\\server\\share\\seed.par".into());
    let read = gathered(
        vec![
            location(53, path("C:\\Data\\options.xml")),
            location(23, LocationValue::NotSet),
            location(24, LocationValue::Refused("Solid Edge refused it".into())),
            location(262, path("\\\\server\\share\\seed.par")),
            location(265, path("N:\\Shared\\materials.mtl")),
            location(263, path("C:\\Gone")),
        ],
        None,
    );
    let text = answer(read, plan(DataCheck::Locations, None), &disk(fs)).await;
    let expected_lines = [
        "- Admin options file: \"C:\\Data\\options.xml\" (local, ok)",
        "- Folder map file: not set",
        "- Search scope file: not set (Solid Edge refused it)",
        "- Property seed file: \"\\\\server\\share\\seed.par\" (network, timed out)",
        "- Material table file: \"N:\\Shared\\materials.mtl\" (network, not readable)",
        "- Reports folder: \"C:\\Gone\" (local, missing)",
    ];
    for line in expected_lines {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert!(text.contains("is on a network drive: if the share cannot be reached Solid Edge may not start; keep this on the local disk."), "{text}");
    assert!(text.contains("did not answer within 150 ms"), "{text}");
    assert!(text.contains("cannot be read (denied)"), "{text}");
    assert!(
        text.contains(
            "Reports folder \"C:\\Gone\" does not exist; if Solid Edge is set to use it, restore \
             the file or change the location."
        ),
        "{text}"
    );
    assert!(
        text.ends_with(
            "Summary: 2 network locations, 1 location that does not exist, 1 unreadable location, \
         1 look that timed out.\n"
        ),
        "{text}"
    );
    assert!(!text.contains("Hole database:") && !text.contains("Materials:"), "{text}");
}

/// A workbook in the current layout with headers only; `Threaded` without its last column
/// (Pitch) when `old`.
fn header_only(old: bool) -> Workbook {
    let mut sheets =
        vec![Sheet::new(SHEETS[0], Vec::new()), Sheet::new(SHEETS[1], vec![vec!["mm".into()]])];
    for layout in DATA_SHEETS {
        let mut header: Vec<String> = layout.columns.iter().map(|c| (*c).to_owned()).collect();
        if old && layout.name == "Threaded" {
            header.pop();
        }
        sheets.push(Sheet::new(layout.name, vec![header]));
    }
    Workbook { sheets }
}

#[tokio::test]
async fn the_hole_database_is_listed_and_each_workbook_checked() {
    let mut fs = FakeFs::default();
    fs.found.insert("C:\\Holes".into(), Found::Readable);
    let names = ["Old.xlsx", "~$Old.xlsx", "readme.txt", "Broken.xlsx", "New.xlsx"];
    fs.names.insert("C:\\Holes".into(), names.map(str::to_owned).to_vec());
    fs.books.insert("C:\\Holes\\Old.xlsx".into(), Ok(header_only(true)));
    fs.books.insert("C:\\Holes\\New.xlsx".into(), Ok(header_only(false)));
    fs.books.insert("C:\\Holes\\Broken.xlsx".into(), Err("invented damage".into()));
    let read = gathered(vec![location(498, path("C:\\Holes"))], None);
    let text = answer(read, plan(DataCheck::Holes, None), &disk(fs)).await;
    assert_eq!(
        text,
        "Solid Edge data files (read only; nothing was changed).\n\nHole database:\n- Folder: \
         \"C:\\Holes\" (local, ok)\n- \"Broken.xlsx\": cannot be read\n- \"New.xlsx\": ok\n- \
         \"Old.xlsx\": 1 finding\n- Solid Edge loads the hole database when it starts: a \
         change to a workbook takes effect only after Solid Edge is restarted.\n\nFindings (2, \
         all listed):\n1. \"Broken.xlsx\" cannot be read: invented damage.\n2. \"Old.xlsx\", sheet \"Threaded\": missing columns: Pitch \
         (Pitch: without it Solid Edge makes tapped holes but refuses a physical (modelled) \
         thread).\n\nSummary: 1 sheet with missing columns, 1 unreadable workbook.\n"
    );
}

#[tokio::test]
async fn an_unset_hole_folder_is_said_and_the_rest_goes_on() {
    let materials = MaterialsRead::Read { libraries: Vec::new() };
    let read = gathered(vec![location(498, LocationValue::NotSet)], Some(materials));
    let text = answer(read, plan(DataCheck::All, None), &disk(FakeFs::default())).await;
    assert!(
        text.contains("- Folder: not set in Solid Edge; there is nothing to check.\n"),
        "{text}"
    );
    assert!(text.contains("Materials:\n- No material libraries.\n"), "{text}");
    assert!(text.ends_with("No findings.\n"), "{text}");
}

fn library(name: &str, read: LibraryRead) -> MaterialLibrary {
    MaterialLibrary { name: name.to_owned(), read }
}

#[tokio::test]
async fn materials_count_missing_densities_and_cut_the_list() {
    let without: Vec<String> = (1..=13).map(|n| format!("Grade {n}")).collect();
    let materials = MaterialsRead::Read {
        libraries: vec![
            library(
                "Metals",
                LibraryRead::Read {
                    materials: 40,
                    without_density: without,
                    unreadable: Vec::new(),
                },
            ),
            library(
                "Empty",
                LibraryRead::Read {
                    materials: 0,
                    without_density: Vec::new(),
                    unreadable: Vec::new(),
                },
            ),
            library("Locked", LibraryRead::Unreadable { reason: "refused".into() }),
        ],
    };
    let read = gathered(Vec::new(), Some(materials));
    let text = answer(read, plan(DataCheck::Materials, None), &disk(FakeFs::default())).await;
    for line in [
        "- \"Metals\": 40 materials, 13 without density\n",
        "- \"Empty\": no materials\n",
        "- \"Locked\": cannot be read\n",
        "Material library \"Metals\": 13 of 40 materials have no density: Grade 1, Grade 2, \
         Grade 3, Grade 4, Grade 5, Grade 6, Grade 7, Grade 8, Grade 9, Grade 10 and 3 more.",
        "Material library \"Locked\" cannot be read: refused.",
        "Summary: 1 unreadable material library, 1 library with materials without density.\n",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
}

#[tokio::test]
async fn the_limit_cuts_the_list_but_never_the_total() {
    let locations = (0..3).map(|n| location(LOCATIONS[n].constant, path("N:\\x"))).collect();
    let read = gathered(locations, None);
    let mut fs = FakeFs::default();
    fs.found.insert("N:\\x".into(), Found::Readable);
    let text = answer(read, plan(DataCheck::Locations, Some(2)), &disk(fs)).await;
    assert!(
        text.contains("Findings (3; the first 2 listed, raise `limit` up to 200 for more):\n1. "),
        "{text}"
    );
    assert!(text.contains("\n2. ") && !text.contains("\n3. "), "{text}");
    assert!(text.ends_with("Summary: 3 network locations.\n"), "{text}");
}
