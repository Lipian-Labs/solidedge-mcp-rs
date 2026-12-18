// SPDX-License-Identifier: MIT OR Apache-2.0
//! The occurrence tree's text and arguments, written out by hand.

use std::time::Duration;

use super::*;
use crate::backend::{DocumentHeader, DocumentKind};

fn frame_header() -> DocumentHeader {
    DocumentHeader { name: Some("Frame.asm".to_owned()), kind: Some(DocumentKind::Assembly) }
}

/// `tree` of `data` read from Frame.asm with `depth`, `from` and `limit`.
fn render(
    data: &OccurrenceTree,
    depth: usize,
    from: &[usize],
    limit: usize,
    paths: bool,
    max_chars: usize,
) -> String {
    let read = DocumentRead::Read { document: frame_header(), data: data.clone() };
    let request = TreeRequest {
        options: OccurrenceOptions { depth, from: from.to_vec(), max_occurrences: limit },
        paths,
    };
    tree(&read, &request, max_chars).unwrap()
}

fn occ(path: &[usize], name: &str, file: &str) -> OccurrenceInfo {
    OccurrenceInfo {
        path: path.to_vec(),
        read: true,
        name: Some(name.to_owned()),
        file: Some(file.to_owned()),
        quantity: (path.len() == 1).then_some(1),
        visible: Some(true),
        assembly: Some(false),
        reference_only: (path.len() == 1).then_some(false),
        in_reports: Some(true),
        children: None,
    }
}

fn small() -> OccurrenceTree {
    let mut hinge = occ(&[2], "Hinge.asm:1", "C:\\Work\\Hinge.asm");
    hinge.assembly = Some(true);
    hinge.children = Some(2);
    let mut pin2 = occ(&[2, 2], "Pin.par:2", "C:\\Lib\\Pin.par");
    pin2.visible = Some(false);
    let mut bolt = occ(&[3], "Bolt.par:1", "C:\\Lib\\Bolt.par");
    bolt.quantity = Some(4);
    bolt.reference_only = Some(true);
    bolt.in_reports = Some(false);
    OccurrenceTree {
        top_level: 3,
        items: vec![
            occ(&[1], "Base.par:1", "C:\\Work\\Base.par"),
            hinge,
            occ(&[2, 1], "Pin.par:1", "C:\\Lib\\Pin.par"),
            pin2,
            bolt,
        ],
        next: None,
        suppressed: Suppressed::default(),
        stats: ReadStats { occurrences: 5, calls: 44, elapsed: Duration::from_micros(23_460) },
    }
}

#[test]
fn a_tree_is_indented_with_paths_files_and_flags() {
    assert_eq!(
        render(&small(), 2, &[], 200, false, 24_000),
        "Occurrences of \"Frame.asm\" (assembly), 2 levels: 3 at the top level.\n\
         - 1 \"Base.par:1\", file \"Base.par\"\n\
         - 2 \"Hinge.asm:1\", file \"Hinge.asm\", assembly of 2 sub-occurrences\n\
         \x20 - 2/1 \"Pin.par:1\", file \"Pin.par\"\n\
         \x20 - 2/2 \"Pin.par:2\", file \"Pin.par\", hidden\n\
         - 3 \"Bolt.par:1\", file \"Bolt.par\", quantity 4, reference only, not in reports\n\
         Read 5 occurrences in 23.5 ms (44 calls to Solid Edge).\n"
    );
}

#[test]
fn full_paths_only_when_asked() {
    let text = render(&small(), 2, &[], 200, true, 24_000);
    assert!(text.contains("- 1 \"Base.par:1\", file \"C:\\Work\\Base.par\"\n"), "{text}");
    assert!(!render(&small(), 2, &[], 200, false, 24_000).contains("C:\\"));
}

#[test]
fn unknown_and_unread_occurrences_say_so() {
    let mut t = small();
    t.items = vec![
        OccurrenceInfo { path: vec![1], ..OccurrenceInfo::default() },
        OccurrenceInfo { path: vec![2], read: true, ..OccurrenceInfo::default() },
        OccurrenceInfo {
            assembly: Some(true),
            ..occ(&[3], "Odd\u{7}\"x\".asm:1", "C:\\Odd\\Odd\u{202e}.asm")
        },
    ];
    t.stats = ReadStats { occurrences: 1, calls: 1, elapsed: Duration::ZERO };
    assert_eq!(
        render(&t, 1, &[], 200, false, 24_000),
        "Occurrences of \"Frame.asm\" (assembly), top level only: 3 at the top level.\n\
         - 1 (Solid Edge did not return this occurrence)\n\
         - 2 (name unknown), file unknown, assembly unknown, quantity unknown, visibility \
         unknown, reference-only unknown, reports unknown\n\
         - 3 \"Odd\\u{7}\\\"x\\\".asm:1\", file \"Odd\\u{202e}.asm\", assembly (its \
         sub-occurrences could not be counted)\n\
         1 occurrence shown could not be read; each keeps its place.\n\
         Read 1 occurrence in 0.0 ms (1 call to Solid Edge).\n"
    );
}

#[test]
fn a_capped_read_names_the_path_to_go_on_from() {
    let mut t = small();
    t.next = Some(vec![3, 1]);
    let text = render(&t, 3, &[2], 5, false, 24_000);
    assert!(
        text.starts_with(
            "Occurrences of \"Frame.asm\" (assembly), 3 levels: 3 at the top level.\nFrom \
             occurrence 2:\n- 1 "
        ),
        "{text}"
    );
    assert!(
        text.ends_with(
            "More: the read stopped after 5 occurrences (`limit`, at most 1000); call again \
             with from=\"3/1\" and depth=3 to go on.\nRead 5 occurrences in 23.5 ms (44 calls to Solid \
             Edge).\n"
        ),
        "{text}"
    );
}

#[test]
fn the_size_limit_cuts_on_a_row_and_keeps_the_footer() {
    let mut t = small();
    t.items = (1..=300)
        .map(|i| occ(&[i], &format!("{i:03}{}", "W".repeat(150)), "C:\\Lib\\Part.par"))
        .collect();
    t.top_level = 300;
    t.next = Some(vec![301]);
    let text = render(&t, 1, &[], 300, false, 24_000);
    assert!(text.chars().count() <= 24_000);
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 100 && rows < 300, "{rows}");
    assert!(text.lines().filter(|l| l.starts_with("- ")).all(|l| l.ends_with("\"Part.par\"")));
    assert!(
        text.ends_with(&format!(
            "More: this answer reached its size limit; call again with from=\"{}\" to go \
             on.\nRead 5 occurrences in 23.5 ms (44 calls to Solid Edge).\n",
            rows + 1
        )),
        "{}",
        &text[text.len() - 300..]
    );
}

#[test]
fn an_empty_assembly() {
    let t = OccurrenceTree {
        stats: ReadStats { occurrences: 0, calls: 5, elapsed: Duration::from_millis(2) },
        ..OccurrenceTree::default()
    };
    assert_eq!(
        render(&t, 1, &[], 200, false, 24_000),
        "Occurrences of \"Frame.asm\" (assembly), top level only: 0 at the top level.\n\
         The assembly has no occurrences.\n\
         Read 0 occurrences in 2.0 ms (5 calls to Solid Edge).\n"
    );
}

#[test]
fn wrong_kinds_and_no_active_document_are_error_results() {
    let request = TreeRequest::new(&OccurrencesArgs::default()).unwrap();
    let widget =
        DocumentHeader { name: Some("Widget.par".to_owned()), kind: Some(DocumentKind::Part) };
    assert_eq!(
        tree(&DocumentRead::WrongKind { document: widget }, &request, 24_000).unwrap_err(),
        "\"Widget.par\" (part) cannot be read by se_occurrences: it reads assembly documents \
         (assembly, weldment assembly and synchronous assembly)."
    );
    assert!(
        tree(&DocumentRead::NoActiveDocument, &request, 24_000)
            .unwrap_err()
            .starts_with("No document is active in Solid Edge.")
    );
}

#[test]
fn a_page_cut_by_the_size_limit_goes_on_after_the_last_row_shown_at_the_same_depth() {
    // Unreadable and readable rows alternate, three levels deep; the cut falls inside.
    let mut t = small();
    t.items = (1..=400)
        .map(|i| {
            let path = [7, 2, i];
            if i % 2 == 0 {
                OccurrenceInfo { path: path.to_vec(), ..OccurrenceInfo::default() }
            } else {
                occ(&path, &format!("{i:03}{}", "W".repeat(150)), "C:\\Lib\\Part.par")
            }
        })
        .collect();
    t.next = None;
    let text = render(&t, 3, &[7, 2, 1], 400, false, 24_000);
    assert!(text.chars().count() <= 24_000);
    let rows: Vec<&str> = text.lines().filter(|l| l.trim_start().starts_with("- 7/2/")).collect();
    assert!(rows.len() > 100 && rows.len() < 400, "{}", rows.len());
    let last = rows.len();
    assert!(rows[last - 1].contains(&format!("- 7/2/{last} ")), "{}", rows[last - 1]);
    assert!(
        text.contains(&format!(
            "More: this answer reached its size limit; call again with from=\"7/2/{}\" and \
             depth=3 to go on.\n{} occurrences shown could not be read; each keeps its place.\n",
            last + 1,
            last / 2
        )),
        "{}",
        &text[text.len() - 400..]
    );
}

#[test]
fn paths_parse_strictly() {
    assert_eq!(parse_path(" 2/5 /1"), Ok(vec![2, 5, 1]));
    assert_eq!(parse_path("7"), Ok(vec![7]));
    for bad in ["", "0", "2//1", "a/1", "-1", "1/2/3/4/5/6/7/8/9", "1.2", "9999999999"] {
        assert!(parse_path(bad).is_err(), "{bad}");
    }
    assert_eq!(path_text(&[3, 1]), "3/1");
}

#[test]
fn arguments_get_defaults_and_limits() {
    let r = TreeRequest::new(&OccurrencesArgs::default()).unwrap();
    assert_eq!(r.options, OccurrenceOptions { depth: 1, from: Vec::new(), max_occurrences: 200 });
    let r = TreeRequest::new(&OccurrencesArgs {
        document: Some("  Frame.asm ".to_owned()),
        depth: Some(99),
        limit: Some(5000),
        offset: Some(4),
        paths: Some(true),
        ..OccurrencesArgs::default()
    })
    .unwrap();
    assert_eq!((r.options.depth, r.options.max_occurrences), (8, 1000));
    assert_eq!(r.options.from, [5], "offset 4 is the fifth top-level occurrence");
    assert!(r.paths);
    let r = TreeRequest::new(&OccurrencesArgs {
        depth: Some(3),
        offset: Some(4),
        from: Some("2/1".to_owned()),
        ..OccurrencesArgs::default()
    })
    .unwrap();
    assert_eq!(r.options.from, [2, 1], "from wins over offset");
    assert_eq!(
        TreeRequest::new(&OccurrencesArgs {
            from: Some("2/1".to_owned()),
            ..OccurrencesArgs::default()
        })
        .unwrap_err(),
        "`from` \"2/1\" is 2 levels deep, below `depth` 1; give a `depth` of at least 2."
    );
    assert_eq!(
        TreeRequest::new(&OccurrencesArgs {
            from: Some("1/".repeat(100)),
            ..OccurrencesArgs::default()
        })
        .unwrap_err(),
        "`from` is 200 bytes long, over the 128-byte limit; shorten it."
    );
}

fn hidden(name: &str, file: &str) -> SuppressedComponent {
    SuppressedComponent { name: Some(name.to_owned()), id: Some(7), file: Some(file.to_owned()) }
}

/// `small()` with `suppressed`, at depth 2 with full paths when `paths`.
fn render_suppressed(suppressed: Suppressed, paths: bool) -> String {
    let mut t = small();
    t.suppressed = suppressed;
    render(&t, 2, &[], 200, paths, 24_000)
}

#[test]
fn suppressed_occurrences_are_listed_after_the_rows() {
    let two = Suppressed::Read {
        count: 2,
        components: vec![
            hidden("Bolt.par:2", "C:\\Lib\\Bolt.par"),
            SuppressedComponent { name: None, id: None, file: None },
        ],
        capped: false,
    };
    assert_eq!(
        render_suppressed(two.clone(), false),
        "Occurrences of \"Frame.asm\" (assembly), 2 levels: 3 at the top level.\n\
         - 1 \"Base.par:1\", file \"Base.par\"\n\
         - 2 \"Hinge.asm:1\", file \"Hinge.asm\", assembly of 2 sub-occurrences\n\
         \x20 - 2/1 \"Pin.par:1\", file \"Pin.par\"\n\
         \x20 - 2/2 \"Pin.par:2\", file \"Pin.par\", hidden\n\
         - 3 \"Bolt.par:1\", file \"Bolt.par\", quantity 4, reference only, not in reports\n\
         Suppressed (not in the list above): 2\n\
         - \"Bolt.par:2\", file \"Bolt.par\"\n\
         - (name unknown), file unknown\n\
         Read 5 occurrences in 23.5 ms (44 calls to Solid Edge).\n"
    );
    let text = render_suppressed(two, true);
    assert!(text.contains("\n- \"Bolt.par:2\", file \"C:\\Lib\\Bolt.par\"\n"), "{text}");
    // None suppressed: no section at all.
    assert!(!render_suppressed(Suppressed::default(), false).contains("Suppressed"));
}

#[test]
fn suppressed_occurrences_left_unread_are_counted() {
    let capped = Suppressed::Read {
        count: 5,
        components: vec![hidden("Pin.par:1", "C:\\Lib\\Pin.par"), hidden("Pin.par:2", "Pin.par")],
        capped: true,
    };
    assert!(
        render_suppressed(capped, false).contains(
            "Suppressed (not in the list above): 5\n\
             - \"Pin.par:1\", file \"Pin.par\"\n\
             - \"Pin.par:2\", file \"Pin.par\"\n\
             - and 3 more not read (`limit`)\n\
             Read 5 "
        )
    );
    let short = Suppressed::Read {
        count: 2,
        components: vec![hidden("Pin.par:1", "C:\\Lib\\Pin.par")],
        capped: false,
    };
    let text = render_suppressed(short, false);
    assert!(text.contains("\n- and 1 more that Solid Edge did not return\n"), "{text}");
}

#[test]
fn suppressed_occurrences_that_could_not_be_read_say_so_in_one_line() {
    let mut t = small();
    t.next = Some(vec![3, 1]);
    t.suppressed = Suppressed::Unknown {
        reason: "Solid Edge refused GetSuppressedComponents: no such member".to_owned(),
    };
    let text = render(&t, 3, &[], 5, false, 24_000);
    assert!(
        text.contains(
            "- 3 \"Bolt.par:1\", file \"Bolt.par\", quantity 4, reference only, not in reports\n\
             Suppressed occurrences could not be read (Solid Edge refused \
             GetSuppressedComponents: no such member).\n\
             More: the read stopped after 5 occurrences"
        ),
        "{text}"
    );
}

#[test]
fn an_assembly_whose_occurrences_are_all_suppressed() {
    let t = OccurrenceTree {
        suppressed: Suppressed::Read {
            count: 1,
            components: vec![hidden("Base.par:1", "C:\\Work\\Base.par")],
            capped: false,
        },
        stats: ReadStats { occurrences: 0, calls: 9, elapsed: Duration::from_millis(2) },
        ..OccurrenceTree::default()
    };
    assert_eq!(
        render(&t, 1, &[], 200, false, 24_000),
        "Occurrences of \"Frame.asm\" (assembly), top level only: 0 at the top level.\n\
         The assembly has no occurrences that are not suppressed.\n\
         Suppressed (not in the list above): 1\n\
         - \"Base.par:1\", file \"Base.par\"\n\
         Read 0 occurrences in 2.0 ms (9 calls to Solid Edge).\n"
    );
}

#[test]
fn many_suppressed_occurrences_keep_the_answer_within_its_size() {
    let components: Vec<SuppressedComponent> = (1..=1000)
        .map(|i| hidden(&format!("{i:04}{}", "W".repeat(150)), "C:\\Lib\\Part.par"))
        .collect();
    let mut t = small();
    t.suppressed = Suppressed::Read { count: 1000, components, capped: false };
    let text = render(&t, 2, &[], 200, false, 24_000);
    assert!(text.chars().count() <= 24_000, "{}", text.chars().count());
    let listed = text.lines().filter(|l| l.ends_with(", file \"Part.par\"")).count();
    assert!(listed > 10 && listed < 1000, "{listed}");
    assert!(
        text.contains(&format!(
            "\n- and {} more not shown (this answer's size limit)\nRead 5 ",
            1000_usize.checked_sub(listed).unwrap()
        )),
        "{text}"
    );
}
