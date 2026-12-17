// SPDX-License-Identifier: MIT OR Apache-2.0
//! The graph, its loops, trees and warnings on invented documents and formulas.

use super::direction::{Evidence, against, not_updated};
use super::graph::{Graph, Node, Outside, formula_counts};
use super::loops::{components, loop_with, shortest_loop};
use super::tree::{Direction, tree};
use super::*;

/// An entry: name, system name, formula.
type E<'a> = (&'a str, &'a str, &'a str);

fn doc(index: usize, path: &str, kind: DocumentKind, entries: &[E<'_>]) -> DriveDocument {
    let mut d = DriveDocument::new(Some(index), TableState::Read);
    d.name = Some(path.rsplit('\\').next().unwrap().to_owned());
    d.full_path = Some(path.to_owned());
    d.kind = Some(kind);
    d.total = entries.len();
    d.entries = entries
        .iter()
        .map(|(name, system, formula)| DriveEntry {
            name: Some((*name).to_owned()),
            system_name: Some((*system).to_owned()),
            formula: Some((*formula).to_owned()),
            value: Some(1.0),
            units: Some(1),
        })
        .collect();
    d
}

fn read(documents: Vec<DriveDocument>) -> DrivesRead {
    DrivesRead { open: documents.len(), documents, stopped: None, stats: DriveStats::default() }
}

fn node(g: &Graph, d: usize, name: &str) -> usize {
    g.entry_node(d, g.find(d, name).unwrap()).unwrap()
}

/// A loop as "doc:name" steps.
fn names(r: &DrivesRead, g: &Graph, path: &[usize]) -> Vec<String> {
    path.iter()
        .map(|&n| match &g.nodes[n] {
            Node::Entry { doc, entry } => {
                format!("{doc}:{}", r.documents[*doc].entries[*entry].name.clone().unwrap())
            }
            Node::Outside(o) => format!("{o:?}"),
        })
        .collect()
}

const TOP: &str = "C:\\Work\\Top.asm";
const POST: &str = "C:\\Work\\Post.par";
const RAIL: &str = "C:\\Work\\Rail.par";

#[test]
fn names_in_nested_ifs_strings_and_longer_names() {
    let r = read(vec![doc(
        0,
        POST,
        DocumentKind::Part,
        &[
            ("W", "V1", ""),
            ("Width", "V2", ""),
            ("Width_2", "V3", ""),
            ("Out", "V4", "IF(width > 2, Width_2*2, IF(W < 1, \"Width\", 2 in))"),
        ],
    )]);
    let g = Graph::build(&r);
    let out = node(&g, 0, "Out");
    let used = names(&r, &g, &g.uses[out]);
    assert_eq!(used, ["0:Width", "0:Width_2", "0:W"]);
    assert!(components(&g).is_empty());
    assert_eq!(formula_counts(&r, 0), (1, 0));
}

#[test]
fn a_loop_in_one_document_is_found() {
    let r = read(vec![doc(
        0,
        POST,
        DocumentKind::Part,
        &[("A", "V1", "B/2"), ("B", "V2", "A*2"), ("C", "V3", "A")],
    )]);
    let g = Graph::build(&r);
    let found = components(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(names(&r, &g, &shortest_loop(&g, &found[0])), ["0:A", "0:B", "0:A"]);
}

/// Top.asm A1_Width links to Post.par REF_W (0x10 = 16), and REF_W links back to Top.asm
/// A1_Width (0x1166 = 4454).
fn two_file_loop() -> DrivesRead {
    let top = [("A1_Width", "V4454", "@'C:\\Work\\Post.par'!'10'")];
    let post = [("REF_W", "V16", "@'c:/work/top.ASM'!'1166' * 2")];
    read(vec![
        doc(0, TOP, DocumentKind::Assembly, &top),
        doc(1, POST, DocumentKind::Part, &post),
    ])
}

#[test]
fn a_loop_over_two_documents_is_found() {
    let r = two_file_loop();
    let g = Graph::build(&r);
    let found = components(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(
        names(&r, &g, &shortest_loop(&g, &found[0])),
        ["0:A1_Width", "1:REF_W", "0:A1_Width"]
    );
}

#[test]
fn a_loop_over_three_documents_is_found() {
    let r = read(vec![
        doc(0, TOP, DocumentKind::Assembly, &[("X", "V1", "@'C:\\Work\\Post.par'!'2'")]),
        doc(1, POST, DocumentKind::Part, &[("Y", "V2", "@'C:\\Work\\Rail.par'!'3' + 1")]),
        doc(2, RAIL, DocumentKind::Part, &[("Z", "V3", "@'C:\\Work\\Top.asm'!'1'")]),
    ]);
    let g = Graph::build(&r);
    let found = components(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(names(&r, &g, &shortest_loop(&g, &found[0])), ["0:X", "1:Y", "2:Z", "0:X"]);
}

#[test]
fn two_loops_sharing_a_node_are_one_component_with_a_shortest_loop() {
    let r = read(vec![doc(
        0,
        POST,
        DocumentKind::Part,
        &[("A", "V1", "B"), ("B", "V2", "A + C"), ("C", "V3", "B"), ("D", "V4", "C")],
    )]);
    let g = Graph::build(&r);
    let found = components(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].len(), 3);
    assert_eq!(shortest_loop(&g, &found[0]).len(), 3);
}

#[test]
fn a_file_level_two_way_link_is_no_loop_but_warns_against_the_direction() {
    let mut top = doc(
        0,
        TOP,
        DocumentKind::Assembly,
        &[("Width", "V1", ""), ("PostH", "V2", "@'C:\\Work\\Post.par'!'B'")],
    );
    top.children = Some(Children { files: vec![POST.to_owned()], total: 1 });
    let post = doc(
        1,
        POST,
        DocumentKind::Part,
        &[("REF_W", "V10", "@'C:\\Work\\Top.asm'!'1'"), ("Height", "V11", "")],
    );
    let r = read(vec![top, post]);
    let g = Graph::build(&r);
    assert!(components(&g).is_empty());
    let warned = against(&r, &g);
    assert_eq!(warned.len(), 1);
    assert_eq!(warned[0].evidence, Evidence::Contains);
    assert_eq!(names(&r, &g, &[warned[0].from, warned[0].to]), ["0:PostH", "1:Height"]);
    // Without its occurrences, only by type.
    let mut r = r;
    r.documents[0].children = None;
    let g = Graph::build(&r);
    assert_eq!(against(&r, &g)[0].evidence, Evidence::ByType);
    assert_eq!(formula_counts(&r, 0), (1, 1));
}

#[test]
fn unresolved_links_are_outside_nodes() {
    let mut post = doc(1, POST, DocumentKind::Part, &[("A", "V1", "")]);
    post.total = 5;
    post.cut = Some(Stop::Cap);
    let r = read(vec![
        doc(
            0,
            TOP,
            DocumentKind::Assembly,
            &[
                ("X", "V1", "@'D:\\Gone\\Base.par'!'1166'"),
                ("Y", "V2", "@'D:\\gone\\base.par'!'1166' + @'C:\\Work\\Post.par'!'FF'"),
                ("Z", "V3", "@'C:\\Work\\Post.par'!'zz'"),
            ],
        ),
        post,
    ]);
    let g = Graph::build(&r);
    let x = node(&g, 0, "X");
    let y = node(&g, 0, "Y");
    assert_eq!(g.uses[x][0], g.uses[y][0], "one node per source");
    assert_eq!(
        g.nodes[g.uses[x][0]],
        Node::Outside(Outside::NotOpen {
            path: "D:\\Gone\\Base.par".to_owned(),
            system: "V4454".to_owned()
        })
    );
    assert_eq!(
        g.nodes[g.uses[y][1]],
        Node::Outside(Outside::NotFound { doc: 1, system: "V255".to_owned(), complete: false })
    );
    let z = node(&g, 0, "Z");
    assert!(matches!(&g.nodes[g.uses[z][0]], Node::Outside(Outside::Unreadable { .. })));
    assert!(!r.is_complete());
}

#[test]
fn a_self_link_is_a_loop_of_one() {
    let entries = [("A", "V7", "@'C:\\Work\\Post.par'!'7'")];
    let r = read(vec![doc(0, POST, DocumentKind::Part, &entries)]);
    let g = Graph::build(&r);
    let found = components(&g);
    assert_eq!(found, [vec![0]]);
    assert_eq!(names(&r, &g, &shortest_loop(&g, &found[0])), ["0:A", "0:A"]);
}

#[test]
fn the_check_finds_a_loop_a_new_formula_would_close_across_files() {
    let r = read(vec![
        doc(0, TOP, DocumentKind::Assembly, &[("Width", "V1", ""), ("Half", "V2", "Width/2")]),
        doc(1, POST, DocumentKind::Part, &[("REF", "V3", "@'C:\\Work\\Top.asm'!'2'")]),
    ]);
    let mut g = Graph::build(&r);
    let width = node(&g, 0, "Width");
    let uses = g.targets(&r, 0, "@'C:\\Work\\Post.par'!'3' + 1");
    let closed = loop_with(&g, width, &uses).unwrap();
    assert_eq!(names(&r, &g, &closed), ["0:Width", "1:REF", "0:Half", "0:Width"]);
    let uses = g.targets(&r, 0, "2 in");
    assert_eq!(loop_with(&g, width, &uses), None);
    let uses = g.targets(&r, 0, "width + 1");
    assert_eq!(loop_with(&g, width, &uses).unwrap(), [width, width]);
    assert_eq!(g.unknown_names(0, "Width + Depth"), ["Depth"]);
}

#[test]
fn the_same_file_name_in_two_folders_is_two_documents() {
    let r = read(vec![
        doc(0, "C:\\A\\Post.par", DocumentKind::Part, &[("P", "V1", "")]),
        doc(1, "C:\\B\\Post.par", DocumentKind::Part, &[("P", "V1", "")]),
        doc(2, TOP, DocumentKind::Assembly, &[("X", "V9", "@'C:\\B\\Post.par'!'1'")]),
    ]);
    let g = Graph::build(&r);
    let x = node(&g, 2, "X");
    assert_eq!(g.entry_of(g.uses[x][0]), Some((1, 0)));
}

#[test]
fn partial_reads_are_not_complete() {
    let r = two_file_loop();
    assert!(r.is_complete());
    let mut gone = r.clone();
    gone.documents[1].state = TableState::Gone;
    assert!(!gone.is_complete());
    let mut timed = r.clone();
    timed.stopped = Some(Stop::Time);
    assert!(!timed.is_complete());
    let mut more = r;
    more.open = 3;
    assert!(!more.is_complete());
}

#[test]
fn a_plain_link_older_than_its_source_is_not_updated() {
    let mut r = two_file_loop();
    r.documents[1].entries[0].formula = Some("@'C:\\Work\\Top.asm'!'1166'".to_owned());
    let g = Graph::build(&r);
    let reference = node(&g, 1, "REF_W");
    assert!(!not_updated(&r, &g, reference));
    r.documents[0].entries[0].value = Some(2.0);
    let g = Graph::build(&r);
    assert!(not_updated(&r, &g, reference));
    r.documents[0].entries[0].units = Some(2);
    assert!(!not_updated(&r, &g, reference));
}

#[test]
fn trees_mark_shared_nodes_and_stop_at_the_depth() {
    let r = read(vec![doc(
        0,
        POST,
        DocumentKind::Part,
        &[("A", "V1", ""), ("B", "V2", "A"), ("C", "V3", "A"), ("D", "V4", "B + C")],
    )]);
    let g = Graph::build(&r);
    let up = tree(&g, node(&g, 0, "D"), Direction::Up, (3, 100));
    let rows: Vec<(usize, bool)> = up.rows.iter().map(|r| (r.depth, r.repeat)).collect();
    assert_eq!(rows, [(0, false), (1, false), (2, false), (1, false), (2, true)]);
    let down = tree(&g, node(&g, 0, "A"), Direction::Down, (1, 100));
    assert_eq!(down.rows.len(), 3);
    assert_eq!(down.rows[1].hidden, 1);
    assert!(tree(&g, node(&g, 0, "A"), Direction::Down, (3, 2)).cut);
}

#[test]
fn a_long_chain_needs_no_deep_recursion() {
    let n = 50_000;
    let next = |i: usize| if i + 1 < n { format!("N{}", i + 1) } else { "N0".to_owned() };
    let entries: Vec<(String, String, String)> =
        (0..n).map(|i| (format!("N{i}"), format!("V{i}"), next(i))).collect();
    let borrowed: Vec<E<'_>> =
        entries.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
    let r = read(vec![doc(0, POST, DocumentKind::Part, &borrowed)]);
    let g = Graph::build(&r);
    let found = components(&g);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].len(), n);
    assert_eq!(shortest_loop(&g, &found[0]).len(), n + 1);
}
