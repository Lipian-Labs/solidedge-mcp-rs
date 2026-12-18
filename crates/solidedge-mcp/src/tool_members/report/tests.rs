// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Markdown of a small hand-made scan, with and without the missing names.

use super::*;
use crate::coverage::Provenance;
use crate::tool_members::scan::{Flaw, Problem};

/// One tool driving a type the index has and one it does not.
fn small_scan() -> Scan {
    let provenance = Provenance {
        solid_edge_version: Some("2030".to_owned()),
        built_on: Some("2030-01-02".to_owned()),
    };
    let widget = TypeCounts {
        type_name: "Widget",
        in_index: true,
        members: 6,
        used: 2,
        offered: 1,
        not_applicable: 1,
        missing: vec!["Delete".to_owned(), "Stamp".to_owned()],
    };
    let gear = TypeCounts {
        type_name: "Gear",
        in_index: true,
        members: 3,
        used: 1,
        offered: 2,
        not_applicable: 0,
        missing: Vec::new(),
    };
    let types = vec![widget, gear, TypeCounts::absent("Gadget")];
    let (tool, library) = ("se_widget", "DemoLib");
    let problem = Problem { tool, library, type_name: "Gadget", flaw: Flaw::UnknownType };
    let tools = vec![ToolCounts { tool, types }];
    Scan { provenance, tools, problems: vec![problem] }
}

const GOLDEN: &str = "# Members of the types the tools drive

Index: Solid Edge 2030, built 2030-01-02.

For each modeling tool, the API types it drives and how many of their members the tool uses \
itself, offers as a tool option, leaves out as not applicable, or does not list yet (missing). \
Made by `solidedge-mcp tool-members`; counts only.

## `se_widget`

| Type | Members | Used | Offered | Not applicable | Missing |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Widget` | 6 | 2 | 1 | 1 | 2 |
| `Gear` | 3 | 1 | 2 | 0 | 0 |
| `Gadget` (not in the index) | 0 | 0 | 0 | 0 | 0 |
| All types | 9 | 3 | 3 | 1 | 2 |

Not counted: 1 manifest entries that the index does not have or that are listed twice.
";

#[test]
fn the_report_holds_one_table_per_tool_and_counts_only() {
    let report = render(&small_scan(), false);
    assert_eq!(report, GOLDEN);
    assert!(!report.contains("Stamp"));
}

#[test]
fn names_lists_the_missing_members_under_the_table() {
    let report = render(&small_scan(), true);
    assert!(report.contains("; with the names of the missing members, for local use only."));
    let expected = "| All types | 9 | 3 | 3 | 1 | 2 |\n\nMissing members:\n\n- `Widget`: \
                    `Delete`, `Stamp`\n\nNot counted:";
    assert!(report.contains(expected), "{report}");
    // A type with nothing missing gets no line.
    assert!(!report.contains("- `Gear`"), "{report}");
}

#[test]
fn a_clean_scan_has_no_not_counted_line() {
    let mut scan = small_scan();
    scan.problems.clear();
    let report = render(&scan, false);
    assert!(!report.contains("Not counted"), "{report}");
    assert!(report.ends_with("| All types | 9 | 3 | 3 | 1 | 2 |\n"), "{report}");
}
