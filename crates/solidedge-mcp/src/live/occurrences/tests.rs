// SPDX-License-Identifier: MIT OR Apache-2.0
//! The occurrence tree's text and arguments, written out by hand.

use std::time::Duration;

use super::*;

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
        document: Some("Frame.asm".to_owned()),
        kind: Some(DocumentKind::Assembly),
        top_level: 3,
        items: vec![
            occ(&[1], "Base.par:1", "C:\\Work\\Base.par"),
            hinge,
            occ(&[2, 1], "Pin.par:1", "C:\\Lib\\Pin.par"),
            pin2,
            bolt,
        ],
        next: None,
        stats: ReadStats { occurrences: 5, calls: 44, elapsed: Duration::from_micros(23_460) },
    }
}

#[test]
fn a_tree_is_indented_with_paths_files_and_flags() {
    assert_eq!(
        tree(&small(), 2, &[], 200, false, 24_000),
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
    let text = tree(&small(), 2, &[], 200, true, 24_000);
    assert!(text.contains("- 1 \"Base.par:1\", file \"C:\\Work\\Base.par\"\n"), "{text}");
    assert!(!tree(&small(), 2, &[], 200, false, 24_000).contains("C:\\"));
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
        tree(&t, 1, &[], 200, false, 24_000),
        "Occurrences of \"Frame.asm\" (assembly), top level only: 3 at the top level.\n\
         - 1 (Solid Edge did not return this occurrence)\n\
         - 2 (name unknown), file unknown, assembly unknown, quantity unknown, visibility \
         unknown, reference-only unknown, reports unknown\n\
         - 3 \"Odd\\u{7}\\\"x\\\".asm:1\", file \"Odd\\u{202e}.asm\", assembly (its \
         sub-occurrences could not be counted)\n\
         Read 1 occurrence in 0.0 ms (1 call to Solid Edge).\n"
    );
}

#[test]
fn a_capped_read_names_the_path_to_go_on_from() {
    let mut t = small();
    t.next = Some(vec![3, 1]);
    let text = tree(&t, 3, &[2], 5, false, 24_000);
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
             with from=\"3/1\" to go on.\nRead 5 occurrences in 23.5 ms (44 calls to Solid \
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
    let text = tree(&t, 1, &[], 300, false, 24_000);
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
        document: Some("Empty.asm".to_owned()),
        kind: Some(DocumentKind::Assembly),
        stats: ReadStats { occurrences: 0, calls: 5, elapsed: Duration::from_millis(2) },
        ..OccurrenceTree::default()
    };
    assert_eq!(
        tree(&t, 1, &[], 200, false, 24_000),
        "Occurrences of \"Empty.asm\" (assembly), top level only: 0 at the top level.\n\
         The assembly has no occurrences.\n\
         Read 0 occurrences in 2.0 ms (5 calls to Solid Edge).\n"
    );
}

#[test]
fn wrong_types_and_no_active_document_are_sentences() {
    assert_eq!(
        wrong_type("se_occurrences", Some("Widget.par"), DocumentKind::Part),
        "\"Widget.par\" is a part; se_occurrences needs an assembly. It reads assembly, \
         weldment assembly and synchronous assembly documents; se_documents lists the open \
         documents with their types."
    );
    assert!(
        wrong_type("se_bom", None, DocumentKind::AssemblyViewer)
            .starts_with("(name unknown) is an assembly viewer; se_bom needs an assembly.")
    );
    assert!(no_active("se_bom").starts_with("No document is active in Solid Edge, so se_bom"));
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
    assert_eq!(r.document, None);
    assert_eq!(
        r.options,
        OccurrenceOptions {
            document: DocumentRef::Active,
            depth: 1,
            from: Vec::new(),
            max_occurrences: 200
        }
    );
    let r = TreeRequest::new(&OccurrencesArgs {
        document: Some("  Frame.asm ".to_owned()),
        depth: Some(99),
        limit: Some(5000),
        offset: Some(4),
        paths: Some(true),
        ..OccurrencesArgs::default()
    })
    .unwrap();
    assert_eq!(r.document.as_deref(), Some("Frame.asm"));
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
            document: Some("x".repeat(3000)),
            ..OccurrencesArgs::default()
        })
        .unwrap_err(),
        "`document` is 3000 bytes long, over the 2048-byte limit; shorten it."
    );
}
