// SPDX-License-Identifier: MIT OR Apache-2.0
//! The bill of materials' text and arguments, written out by hand.

use std::time::Duration;

use super::*;
use crate::backend::{DocumentKind, ReadStats};

fn row(file: &str, quantity: u64, assembly: Option<bool>) -> BomRow {
    BomRow { file: file.to_owned(), quantity, assembly, occurrences: 1 }
}

fn small() -> Bom {
    Bom {
        document: Some("Frame.asm".to_owned()),
        kind: Some(DocumentKind::Assembly),
        rows: vec![
            row("C:\\Lib\\Bolt.par", 8, Some(false)),
            row("C:\\Work\\Hinge.asm", 2, Some(true)),
            row("C:\\Lib\\Pin.par", 4, Some(false)),
            row("D:\\Old\\pin.PAR", 1, None),
        ],
        complete: true,
        stats: ReadStats { occurrences: 11, calls: 70, elapsed: Duration::from_millis(5) },
        ..Bom::default()
    }
}

fn request(args: &BomArgs) -> BomRequest {
    BomRequest::new(args).unwrap()
}

#[test]
fn a_bom_lists_files_with_totals() {
    assert_eq!(
        bom(&small(), &request(&BomArgs::default()), 24_000),
        "Bill of materials of \"Frame.asm\" (assembly), all levels: 4 distinct files:\n\
         - \"Bolt.par\": 8\n\
         - \"Hinge.asm\": 2, assembly\n\
         - \"Pin.par\": 4, one of 2 files with this name in different folders (`paths: true` \
         shows which)\n\
         - \"pin.PAR\": 1, assembly unknown, one of 2 files with this name in different \
         folders (`paths: true` shows which)\n\
         Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
    );
    let with_paths =
        bom(&small(), &request(&BomArgs { paths: Some(true), ..BomArgs::default() }), 24_000);
    assert!(with_paths.contains("- \"D:\\Old\\pin.PAR\": 1, assembly unknown\n"), "{with_paths}");
}

#[test]
fn what_was_left_out_is_counted() {
    let mut b = small();
    b.rows.truncate(1);
    b.skipped = 2;
    b.unknown_quantity = 1;
    b.unreadable = 3;
    b.unknown_file = 1;
    b.too_deep = 1;
    b.complete = false;
    let r = request(&BomArgs {
        levels: Some(LevelsArg::Top),
        max_occurrences: Some(50),
        ..BomArgs::default()
    });
    assert_eq!(
        bom(&b, &r, 24_000),
        "Bill of materials of \"Frame.asm\" (assembly), top level only: 1 distinct file:\n\
         - \"Bolt.par\": 8\n\
         Left out: 2 occurrences marked reference only or not in reports, with what they \
         contain.\n\
         Counted as 1: 1 top-level occurrence whose quantity Solid Edge did not give.\n\
         Not counted: 3 occurrences Solid Edge did not return, 1 whose file it did not give.\n\
         Not expanded: 1 sub-assembly deeper than 32 levels.\n\
         Incomplete: the read stopped after 50 occurrences (`max_occurrences`, at most \
         10000), so these totals are partial.\n\
         Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
    );
}

#[test]
fn rows_are_paged_by_offset() {
    let r = request(&BomArgs { limit: Some(2), ..BomArgs::default() });
    let text = bom(&small(), &r, 24_000);
    assert!(
        text.starts_with(
            "Bill of materials of \"Frame.asm\" (assembly), all levels: 4 distinct files; files \
             1 to 2 (offset 0):\n- \"Bolt.par\": 8\n- \"Hinge.asm\": 2, assembly\nMore: files 3 \
             to 4 are not shown; call again with offset=2.\n"
        ),
        "{text}"
    );
    let r = request(&BomArgs { offset: Some(3), ..BomArgs::default() });
    let text = bom(&small(), &r, 24_000);
    assert!(text.contains("files 4 to 4 (offset 3):\n- \"pin.PAR\""), "{text}");
    assert!(!text.contains("More:"), "{text}");
    let r = request(&BomArgs { offset: Some(9), ..BomArgs::default() });
    assert_eq!(
        bom(&small(), &r, 24_000),
        "Bill of materials of \"Frame.asm\" (assembly), all levels: 4 distinct files; none at \
         offset 9 (offsets run from 0 to 3).\n\
         Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
    );
}

#[test]
fn the_size_limit_cuts_on_a_row_and_keeps_the_footer() {
    let mut b = small();
    b.rows = (0..1000)
        .map(|i| row(&format!("C:\\P\\{i:04}{}.par", "Q".repeat(120)), 1, Some(false)))
        .collect();
    b.complete = false;
    let r = request(&BomArgs { limit: Some(1000), ..BomArgs::default() });
    let text = bom(&b, &r, 24_000);
    assert!(text.chars().count() <= 24_000);
    let shown = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(shown > 50 && shown < 1000, "{shown}");
    assert!(
        text.contains(&format!(
            "More: files {} to 1000 are not shown (this answer reached its size limit); call \
             again with offset={shown}.\n",
            shown + 1
        )),
        "{text}"
    );
    assert!(text.contains("Incomplete: the read stopped after 2000 occurrences"));
    assert!(text.ends_with("(70 calls to Solid Edge).\n"));
}

#[test]
fn an_assembly_with_nothing_to_list() {
    let b = Bom { rows: Vec::new(), ..small() };
    assert_eq!(
        bom(&b, &request(&BomArgs::default()), 24_000),
        "Bill of materials of \"Frame.asm\" (assembly), all levels: 0 distinct files.\n\
         Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
    );
}

#[test]
fn arguments_get_defaults_and_limits() {
    let r = request(&BomArgs::default());
    assert_eq!(
        (
            r.document.clone(),
            r.options.levels,
            r.options.max_occurrences,
            r.offset,
            r.limit,
            r.paths
        ),
        (None, BomLevels::All, 2000, 0, 200, false)
    );
    let r = request(&BomArgs {
        document: Some(" C:\\Work\\Frame.asm ".to_owned()),
        levels: Some(LevelsArg::Top),
        limit: Some(0),
        max_occurrences: Some(99_999),
        ..BomArgs::default()
    });
    assert_eq!(r.document.as_deref(), Some("C:\\Work\\Frame.asm"));
    assert_eq!((r.options.levels, r.options.max_occurrences, r.limit), (BomLevels::Top, 10_000, 1));
}
