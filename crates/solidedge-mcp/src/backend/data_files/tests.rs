// SPDX-License-Identifier: MIT OR Apache-2.0
//! The pure parts of `se_data_files`: the closed list of settings, network classification, and
//! the hole database checks on workbooks built in memory. Every name, size and path is invented.

use super::holes::{HoleFinding, Misplaced, check_workbook, workbook_names};
use super::layout::{DATA_SHEETS, PITCH, SHEETS, THREADED_SHEET};
use super::place::{DriveTypes, Place, place_of};
use super::workbook::{Sheet, Workbook};
use super::{LOCATIONS, LocationSet};

/// Drive types from a list of remote letters.
struct Remote(&'static [char]);

impl DriveTypes for Remote {
    fn is_remote(&self, letter: char) -> bool {
        self.0.contains(&letter.to_ascii_uppercase())
    }
}

#[test]
fn the_settings_list_is_closed_and_never_holds_the_system_information() {
    assert_eq!(LOCATIONS.len(), 14);
    assert!(LOCATIONS.iter().all(|l| l.constant != 46));
    let constants: Vec<i64> = LocationSet::All.list().iter().map(|l| l.constant).collect();
    assert_eq!(constants, [53, 23, 24, 51, 443, 260, 262, 263, 264, 265, 266, 267, 272, 498]);
    let holes: Vec<i64> = LocationSet::HoleFolder.list().iter().map(|l| l.constant).collect();
    assert_eq!(holes, [498]);
    assert!(LocationSet::None.list().is_empty());
}

#[test]
fn paths_are_classified_local_or_network() {
    let drives = Remote(&['N', 'Z']);
    for (path, place) in [
        ("C:\\Data\\file.xml", Place::Local),
        ("c:/Data/file.xml", Place::Local),
        ("N:\\Shared\\file.xml", Place::Network),
        ("z:\\file.xml", Place::Network),
        ("\\\\server\\share\\file.xml", Place::Network),
        ("//server/share/file.xml", Place::Network),
        (" \\\\server\\share", Place::Network),
        ("relative\\file.xml", Place::Local),
    ] {
        assert_eq!(place_of(path, &drives), place, "{path}");
    }
    assert_eq!(Place::Network.word(), "network");
    assert_eq!(Place::Local.word(), "local");
}

#[test]
fn workbooks_are_the_xlsx_files_without_lock_files() {
    let names: Vec<String> =
        ["b.XLSX", "~$b.xlsx", "notes.txt", "A.xlsx", "old.xls"].map(str::to_owned).to_vec();
    assert_eq!(workbook_names(&names), ["A.xlsx", "b.XLSX"]);
}

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|c| (*c).to_owned()).collect()
}

/// A data sheet with the current header and `rows` below it, each filling the columns named
/// (others empty).
fn data_sheet(name: &str, rows: &[&[(&str, &str)]]) -> Sheet {
    let layout = DATA_SHEETS.iter().find(|l| l.name == name).unwrap();
    let mut grid = vec![row(layout.columns)];
    for cells in rows {
        grid.push(
            layout
                .columns
                .iter()
                .map(|column| {
                    cells
                        .iter()
                        .find(|(c, _)| c == column)
                        .map_or(String::new(), |(_, v)| (*v).to_owned())
                })
                .collect(),
        );
    }
    Sheet::new(name, grid)
}

const THREAD_TYPE: &str = "Thread Type - Standard(1), Straight(2) or Tapered(3)";

/// A clean workbook in the current layout: two sizes per data sheet, then trailing empty rows.
fn clean() -> Workbook {
    let full = |size: &'static str| -> Vec<(&'static str, &'static str)> {
        vec![
            (THREAD_TYPE, "1"),
            ("Sub Type", "Coarse"),
            ("Size", size),
            ("Nominal Diameter", "6"),
            ("Hole Diameter", "6.4"),
            (PITCH, "1"),
        ]
    };
    let (m6, m8) = (full("M6"), full("M8"));
    let rows = [m6.as_slice(), m8.as_slice()];
    let mut sheets = vec![
        Sheet::new("Instructions", vec![row(&["Invented notes"])]),
        Sheet::new("Units", vec![row(&["mm"])]),
    ];
    for name in ["Simple", "Threaded", "Counterbore", "Countersink"] {
        let mut sheet = data_sheet(name, &rows);
        sheet.rows.push(Vec::new());
        sheet.rows.push(row(&["", " ", ""]));
        sheets.push(sheet);
    }
    Workbook { sheets }
}

fn sheet_mut<'a>(book: &'a mut Workbook, name: &str) -> &'a mut Sheet {
    book.sheets.iter_mut().find(|s| s.name == name).unwrap()
}

#[test]
fn the_current_layout_with_trailing_empty_rows_is_clean() {
    assert_eq!(check_workbook(&clean()), Vec::new());
    let mut book = clean();
    sheet_mut(&mut book, "Units").rows = vec![row(&[" INCH "])];
    assert_eq!(check_workbook(&book), Vec::new(), "units ignore case and spaces");
}

#[test]
fn a_missing_pitch_column_is_named() {
    let mut book = clean();
    let threaded = sheet_mut(&mut book, THREADED_SHEET);
    for cells in &mut threaded.rows {
        cells.truncate(21);
    }
    assert_eq!(
        check_workbook(&book),
        [HoleFinding::MissingColumns { sheet: "Threaded", columns: vec![PITCH] }]
    );
}

#[test]
fn missing_and_misordered_sheets_are_found() {
    let mut book = clean();
    book.sheets.retain(|s| s.name != "Countersink");
    assert_eq!(check_workbook(&book), [HoleFinding::MissingSheet { sheet: "Countersink" }]);
    let mut book = clean();
    book.sheets.swap(2, 3);
    book.sheets.push(Sheet::new("Extra", Vec::new()));
    let found: Vec<String> =
        ["Instructions", "Units", "Threaded", "Simple", "Counterbore", "Countersink"]
            .map(str::to_owned)
            .to_vec();
    assert_eq!(check_workbook(&book), [HoleFinding::SheetOrder { found }]);
    assert_eq!(SHEETS.len(), 6);
}

#[test]
fn bad_units_are_found() {
    for units in ["cm", "", "millimetre"] {
        let mut book = clean();
        sheet_mut(&mut book, "Units").rows = vec![row(&[units])];
        assert_eq!(
            check_workbook(&book),
            [HoleFinding::BadUnits { found: units.to_owned() }],
            "{units:?}"
        );
    }
}

#[test]
fn rows_with_empty_required_cells_are_counted_with_their_sizes() {
    let mut book = clean();
    let simple = sheet_mut(&mut book, "Simple");
    // A third row with a size but no diameter, a fourth with a diameter but no size.
    let mut third = simple.rows[1].clone();
    third[3] = String::new();
    third[1] = "M10".to_owned();
    let mut fourth = simple.rows[1].clone();
    fourth[1] = " ".to_owned();
    simple.rows.insert(3, third);
    simple.rows.insert(4, fourth);
    assert_eq!(
        check_workbook(&book),
        [
            HoleFinding::EmptyCells {
                sheet: "Simple",
                column: "Size",
                empty: 1,
                rows: 4,
                examples: vec!["row 5".to_owned()],
            },
            HoleFinding::EmptyCells {
                sheet: "Simple",
                column: "Hole Diameter",
                empty: 1,
                rows: 4,
                examples: vec!["M10".to_owned()],
            },
        ]
    );
}

#[test]
fn sizes_without_pitch_are_counted_and_listed_up_to_ten() {
    let mut book = clean();
    let threaded = sheet_mut(&mut book, THREADED_SHEET);
    let pitch = threaded.rows[0].iter().position(|c| c == PITCH).unwrap();
    let template = threaded.rows[1].clone();
    threaded.rows.truncate(1);
    for n in 1..=12 {
        let mut cells = template.clone();
        cells[3] = format!("M{n}");
        if n != 12 {
            cells[pitch] = String::new();
        }
        threaded.rows.push(cells);
    }
    let examples: Vec<String> = (1..=10).map(|n| format!("M{n}")).collect();
    assert_eq!(check_workbook(&book), [HoleFinding::NoPitch { empty: 11, sizes: 12, examples }]);
}

#[test]
fn an_empty_workbook_misses_every_sheet() {
    let findings = check_workbook(&Workbook::default());
    assert_eq!(findings.len(), 6);
    assert!(findings.iter().all(|f| matches!(f, HoleFinding::MissingSheet { .. })));
}

#[test]
fn header_spellings_of_the_standard_workbooks_are_no_finding() {
    let mut book = clean();
    let threaded = sheet_mut(&mut book, THREADED_SHEET);
    threaded.rows[0][0] = "Thread Type - Standard(1). Straight(2) or Tapered(3)".to_owned();
    threaded.rows[0][6] = "Internal Minor".to_owned();
    threaded.rows[0][7] = "External Minor".to_owned();
    threaded.rows[0][17] = "End Chamfe rOffset".to_owned();
    threaded.rows[0].push("Invented extra column".to_owned());
    sheet_mut(&mut book, "Counterbore").rows[0][4] = "CounterboreDiameter".to_owned();
    assert_eq!(check_workbook(&book), Vec::new());
}

#[test]
fn a_deleted_middle_column_shifts_the_rest_and_is_reported_by_position() {
    let mut book = clean();
    for cells in &mut sheet_mut(&mut book, "Simple").rows {
        if cells.len() > 2 {
            cells.remove(2);
        }
    }
    let findings = check_workbook(&book);
    let Some(HoleFinding::MisplacedColumns { sheet: "Simple", columns }) = findings.first() else {
        panic!("{findings:?}")
    };
    assert_eq!(columns.len(), 7);
    assert_eq!(
        columns[0],
        Misplaced { column: 3, found: "Hole Diameter".to_owned(), expected: "Fit" }
    );
    assert_eq!(
        findings.get(1),
        Some(&HoleFinding::MissingColumns { sheet: "Simple", columns: vec!["V Bottom Angle"] })
    );
}

/// `Threaded` with one row per (thread type, size, nominal diameter, pitch).
fn threaded_rows(book: &mut Workbook, rows: &[(&str, &str, &str, &str)]) {
    let threaded = sheet_mut(book, THREADED_SHEET);
    let template = threaded.rows[1].clone();
    threaded.rows.truncate(1);
    for (kind, size, nominal, pitch) in rows {
        let mut cells = template.clone();
        cells[0] = (*kind).to_owned();
        cells[3] = (*size).to_owned();
        cells[4] = (*nominal).to_owned();
        cells[21] = (*pitch).to_owned();
        threaded.rows.push(cells);
    }
}

#[test]
fn pipe_threads_need_no_nominal_diameter_or_pitch() {
    let mut book = clean();
    let rows = [("1", "M6", "6", "1"), ("2", "G1/8", "", ""), ("3", "R1/4", "", "")];
    threaded_rows(&mut book, &rows);
    assert_eq!(check_workbook(&book), Vec::new());
}

#[test]
fn standard_threads_need_nominal_diameter_and_pitch_and_odd_types_are_found() {
    let mut book = clean();
    let rows = [
        ("1", "M6", "", ""),
        ("1.0", "M8", "8", "1.25"),
        ("2", "G1/8", "", ""),
        ("5", "X1", "", ""),
    ];
    threaded_rows(&mut book, &rows);
    assert_eq!(
        check_workbook(&book),
        [
            HoleFinding::BadThreadType { count: 1, examples: vec!["X1".to_owned()] },
            HoleFinding::EmptyCells {
                sheet: "Threaded",
                column: "Nominal Diameter",
                empty: 1,
                rows: 2,
                examples: vec!["M6".to_owned()],
            },
            HoleFinding::NoPitch { empty: 1, sizes: 2, examples: vec!["M6".to_owned()] },
        ]
    );
}
