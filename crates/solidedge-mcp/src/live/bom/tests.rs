// SPDX-License-Identifier: MIT OR Apache-2.0
//! The bill of materials' text and arguments, written out by hand.

use std::time::Duration;

use super::*;
use crate::backend::{DocumentHeader, DocumentKind, ReadStats};

fn row(file: &str, quantity: u64, assembly: Option<bool>) -> BomRow {
    BomRow { file: file.to_owned(), quantity, assembly, occurrences: 1 }
}

fn small() -> Bom {
    Bom {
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

/// `bom` of `data` read from Frame.asm.
fn render(data: &Bom, request: &BomRequest, max_chars: usize) -> String {
    let document =
        DocumentHeader { name: Some("Frame.asm".to_owned()), kind: Some(DocumentKind::Assembly) };
    bom(&DocumentRead::Read { document, data: data.clone() }, request, max_chars).unwrap()
}

fn request(args: &BomArgs) -> BomRequest {
    BomRequest::new(args)
}

const TOTALS: &str = "Totals: each top-level occurrence's Quantity multiplies everything in \
                      its subtree; each sub-occurrence counts once.\n";

#[test]
fn a_bom_lists_files_with_totals_and_says_how_they_are_made() {
    assert_eq!(
        render(&small(), &request(&BomArgs::default()), 24_000),
        format!(
            "Bill of materials of \"Frame.asm\" (assembly), all levels: 4 distinct files:\n\
             - \"Bolt.par\": 8\n\
             - \"Hinge.asm\": 2, assembly\n\
             - \"Pin.par\": 4, one of 2 files with this name in different folders (`paths: true` \
             shows which)\n\
             - \"pin.PAR\": 1, assembly unknown, one of 2 files with this name in different \
             folders (`paths: true` shows which)\n\
             {TOTALS}\
             Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
        )
    );
    let with_paths =
        render(&small(), &request(&BomArgs { paths: Some(true), ..BomArgs::default() }), 24_000);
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
        render(&b, &r, 24_000),
        format!(
            "Bill of materials of \"Frame.asm\" (assembly), top level only: 1 distinct file:\n\
             - \"Bolt.par\": 8\n\
             Left out: 2 occurrences marked reference only or not in reports, with what they \
             contain.\n\
             Counted as 1: 1 top-level occurrence whose quantity Solid Edge did not give.\n\
             Not counted: 3 occurrences Solid Edge did not return, 1 whose file it did not give.\n\
             Not expanded: 1 sub-assembly deeper than 32 levels.\n\
             Incomplete: the read stopped after 50 occurrences (`max_occurrences`, at most \
             10000), so these totals are partial.\n\
             {TOTALS}\
             Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
        )
    );
}

#[test]
fn rows_are_paged_by_offset() {
    let r = request(&BomArgs { limit: Some(2), ..BomArgs::default() });
    let text = render(&small(), &r, 24_000);
    assert!(
        text.starts_with(
            "Bill of materials of \"Frame.asm\" (assembly), all levels: 4 distinct files; files \
             1 to 2 (offset 0):\n- \"Bolt.par\": 8\n- \"Hinge.asm\": 2, assembly\n"
        ),
        "{text}"
    );
    assert!(text.contains("More: files 3 to 4 are not shown; call again with offset=2.\n"));
    let r = request(&BomArgs { offset: Some(3), ..BomArgs::default() });
    let text = render(&small(), &r, 24_000);
    assert!(text.contains("files; file 4 (offset 3):\n- \"pin.PAR\""), "{text}");
    assert!(!text.contains("More:"), "{text}");
    let r = request(&BomArgs { offset: Some(9), ..BomArgs::default() });
    assert_eq!(
        render(&small(), &r, 24_000),
        format!(
            "Bill of materials of \"Frame.asm\" (assembly), all levels: 4 distinct files; none \
             at offset 9 (offsets run from 0 to 3).\n\
             {TOTALS}\
             Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
        )
    );
}

#[test]
fn the_size_limit_cuts_on_a_row_and_goes_on_after_the_last_row_shown() {
    let mut b = small();
    b.rows = (0..1000)
        .map(|i| row(&format!("C:\\P\\{i:04}{}.par", "Q".repeat(120)), 1, Some(false)))
        .collect();
    b.complete = false;
    let r = request(&BomArgs { limit: Some(1000), offset: Some(7), ..BomArgs::default() });
    let text = render(&b, &r, 24_000);
    assert!(text.chars().count() <= 24_000);
    let shown = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(shown > 50 && shown < 993, "{shown}");
    let last = text.lines().rfind(|l| l.starts_with("- ")).unwrap();
    assert!(last.starts_with(&format!("- \"{:04}", 7 + shown - 1)), "{last}");
    assert!(text.contains(&format!("files 8 to {} (offset 7):\n", 7 + shown)), "{}", &text[..300]);
    assert!(
        text.contains(&format!(
            "More: files {} to 1000 are not shown (this answer reached its size limit); call \
             again with offset={}.\n",
            7 + shown + 1,
            7 + shown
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
        render(&b, &request(&BomArgs::default()), 24_000),
        "Bill of materials of \"Frame.asm\" (assembly), all levels: 0 distinct files.\n\
         Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
    );
}

#[test]
fn wrong_kinds_and_no_active_document_are_error_results() {
    let r = request(&BomArgs::default());
    let plan =
        DocumentHeader { name: Some("Plan.dft".to_owned()), kind: Some(DocumentKind::Draft) };
    assert_eq!(
        bom(&DocumentRead::WrongKind { document: plan }, &r, 24_000).unwrap_err(),
        "\"Plan.dft\" (draft) cannot be read by se_bom: it reads assembly documents (assembly, \
         weldment assembly and synchronous assembly)."
    );
    assert!(bom(&DocumentRead::NoActiveDocument, &r, 24_000).is_err());
}

#[test]
fn arguments_get_defaults_and_limits() {
    let r = request(&BomArgs::default());
    assert_eq!(
        (r.options.levels, r.options.max_occurrences, r.offset, r.limit, r.paths),
        (BomLevels::All, 2000, 0, 200, false)
    );
    let r = request(&BomArgs {
        document: Some(" C:\\Work\\Frame.asm ".to_owned()),
        levels: Some(LevelsArg::Top),
        limit: Some(0),
        max_occurrences: Some(99_999),
        ..BomArgs::default()
    });
    assert_eq!((r.options.levels, r.options.max_occurrences, r.limit), (BomLevels::Top, 10_000, 1));
}

#[test]
fn suppressed_occurrences_are_left_out_and_counted() {
    let mut b = small();
    b.rows.truncate(1);
    b.suppressed = Suppressed::Read { count: 2, components: Vec::new(), capped: false };
    assert_eq!(
        render(&b, &request(&BomArgs::default()), 24_000),
        format!(
            "Bill of materials of \"Frame.asm\" (assembly), all levels: 1 distinct file:\n\
             - \"Bolt.par\": 8\n\
             Left out: 2 suppressed (se_occurrences names them).\n\
             {TOTALS}\
             Read 11 occurrences in 5.0 ms (70 calls to Solid Edge).\n"
        )
    );
    b.skipped = 1;
    b.suppressed = Suppressed::Read { count: 1, components: Vec::new(), capped: false };
    let text = render(&b, &request(&BomArgs::default()), 24_000);
    assert!(
        text.contains(
            "\nLeft out: 1 occurrence marked reference only or not in reports, with what it \
             contains; 1 suppressed (se_occurrences names it).\n"
        ),
        "{text}"
    );
}

#[test]
fn suppressed_occurrences_that_could_not_be_counted_say_so() {
    let mut b = small();
    b.suppressed = Suppressed::Unknown { reason: "Solid Edge refused it".to_owned() };
    let text = render(&b, &request(&BomArgs::default()), 24_000);
    assert!(
        text.contains("\nSuppressed occurrences could not be counted (Solid Edge refused it).\n"),
        "{text}"
    );
    assert!(!text.contains("Left out"), "{text}");
}
