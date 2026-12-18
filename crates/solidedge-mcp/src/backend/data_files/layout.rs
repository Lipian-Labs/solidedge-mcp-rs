// SPDX-License-Identifier: MIT OR Apache-2.0
//! The layout of a hole database workbook as Solid Edge 2026 reads it (measured): one `.xlsx` per
//! standard, its sheets in a fixed order, row 1 of each data sheet the header. Solid Edge reads
//! the columns by POSITION, not by their headers: the standard workbooks spell the same header
//! differently (a full stop for a comma, `Internal Minor` for `Internal Minor Diameter`,
//! `CounterboreDiameter`, even `End Chamfe rOffset`), so these labels say which column is
//! expected at each position and are compared loosely (`holes`).
//!
//! An older layout of `Threaded` stops at `V Bottom Angle`: without `Pitch` Solid Edge makes
//! tapped holes but refuses a physical (modelled) thread.

/// The sheets, in the order Solid Edge expects them.
pub const SHEETS: [&str; 6] =
    ["Instructions", "Units", "Simple", "Threaded", "Counterbore", "Countersink"];

/// The sheet whose cell A1 holds the units.
pub const UNITS_SHEET: &str = "Units";
/// The units cell A1 of [`UNITS_SHEET`] may hold.
pub const UNITS: [&str; 2] = ["inch", "mm"];

/// The column that names a hole size.
pub const SIZE: &str = "Size";
/// The column of the sub type.
pub const SUB_TYPE: &str = "Sub Type";
/// The column of the thread pitch, which a physical thread needs.
pub const PITCH: &str = "Pitch";
/// The first column of `Threaded`: the thread type.
pub const THREAD_TYPE: &str = "Thread Type - Standard(1), Straight(2) or Tapered(3)";
/// What a missing [`PITCH`] column means.
pub const PITCH_CONSEQUENCE: &str =
    "without it Solid Edge makes tapped holes but refuses a physical (modelled) thread";

/// One data sheet: its columns, and those every size row must fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataSheet {
    /// The sheet's name.
    pub name: &'static str,
    /// Its header, in order.
    pub columns: &'static [&'static str],
    /// The columns a row with content must fill ([`PITCH`] and, for `Threaded`,
    /// [`STANDARD_ONLY`] are counted on their own).
    pub required: &'static [&'static str],
}

const SIMPLE_COLUMNS: [&str; 10] = [
    SUB_TYPE,
    SIZE,
    "Fit",
    "Hole Diameter",
    "Start Chamfer Offset",
    "Start Chamfer Angle",
    "End Chamfer Offset",
    "End Chamfer Angle",
    "Hole Depth",
    "V Bottom Angle",
];

const THREADED_COLUMNS: [&str; 22] = [
    THREAD_TYPE,
    SUB_TYPE,
    "ThreadFamily",
    SIZE,
    "Nominal Diameter",
    "Tap Drill Diameter",
    "Internal Minor Diameter",
    "External Minor Diameter",
    "Outside Pipe Diameter",
    "Length For External Threads",
    "Inside Pipe Diameter",
    "Length For Internal Threads",
    "Thread Height",
    "Thread Type External",
    "Thread Type Internal",
    "Start Chamfer Offset",
    "Start Chamfer Angle",
    "End Chamfer Offset",
    "End Chamfer Angle",
    "Hole Depth",
    "V Bottom Angle",
    PITCH,
];

const COUNTERBORE_COLUMNS: [&str; 14] = [
    SUB_TYPE,
    SIZE,
    "Fit",
    "Hole Diameter",
    "Counterbore Diameter",
    "Counterbore Depth",
    "Start Chamfer Offset",
    "Start Chamfer Angle",
    "Neck Chamfer Offset",
    "Neck Chamfer Angle",
    "End Chamfer Offset",
    "End Chamfer Angle",
    "Hole Depth",
    "V Bottom Angle",
];

const COUNTERSINK_COLUMNS: [&str; 13] = [
    SUB_TYPE,
    SIZE,
    "Fit",
    "Hole Diameter",
    "Countersink Diameter",
    "Countersink Angle",
    "Countersink Head Clearance",
    "Start Chamfer Offset",
    "Start Chamfer Angle",
    "End Chamfer Offset",
    "End Chamfer Angle",
    "Hole Depth",
    "V Bottom Angle",
];

/// The data sheets, in the order of [`SHEETS`].
pub const DATA_SHEETS: [DataSheet; 4] = [
    DataSheet {
        name: "Simple",
        columns: &SIMPLE_COLUMNS,
        required: &[SUB_TYPE, SIZE, "Hole Diameter"],
    },
    DataSheet {
        name: "Threaded",
        columns: &THREADED_COLUMNS,
        required: &[THREAD_TYPE, SUB_TYPE, SIZE],
    },
    DataSheet {
        name: "Counterbore",
        columns: &COUNTERBORE_COLUMNS,
        required: &[SUB_TYPE, SIZE, "Hole Diameter"],
    },
    DataSheet {
        name: "Countersink",
        columns: &COUNTERSINK_COLUMNS,
        required: &[SUB_TYPE, SIZE, "Hole Diameter"],
    },
];

/// The data sheet whose [`PITCH`] column is checked.
pub const THREADED_SHEET: &str = "Threaded";

/// The thread type of standard threads (column 1 of `Threaded`); 2 and 3 are straight and
/// tapered pipe threads.
pub const STANDARD_THREAD: u8 = 1;
/// Every thread type Solid Edge knows.
pub const THREAD_TYPES: [u8; 3] = [1, 2, 3];
/// The columns of `Threaded` that only standard threads must fill ([`PITCH`] is counted on its
/// own, for standard threads too); pipe threads leave them empty.
pub const STANDARD_ONLY: [&str; 1] = ["Nominal Diameter"];
