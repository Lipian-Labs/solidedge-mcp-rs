// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drives` text on invented documents: loops first, counts, inputs, warnings, trees,
//! the formula check, partial reads, and that full paths stay out unless asked for.

use super::*;
use crate::backend::DocumentKind;
use crate::backend::drives::{DriveDocument, DriveEntry, DriveStats, TableState};

const BIG: usize = 100_000;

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
            value: Some(0.5),
            units: Some(1),
        })
        .collect();
    d
}

fn read(documents: Vec<DriveDocument>) -> DrivesRead {
    DrivesRead { open: documents.len(), documents, stopped: None, stats: DriveStats::default() }
}

/// Top.asm (asked) with an input and a variable that links to Post.par, which links back:
/// a loop across two files. Rail.par follows Top.asm's input; Base.par is not open.
fn model() -> DrivesRead {
    let mut top = doc(
        0,
        "C:\\Work\\Top.asm",
        DocumentKind::Assembly,
        &[("Width", "V1", ""), ("A1_Width", "V4454", "@'C:\\Work\\Post.par'!'10' * 2")],
    );
    top.focus = true;
    let post = [("REF_W", "V16", "@'C:\\Work\\Top.asm'!'1166' / 2")];
    let post = doc(1, "C:\\Work\\Post.par", DocumentKind::Part, &post);
    let rail = [
        ("Len", "V3", "@'C:\\Work\\Top.asm'!'1'"),
        ("Cut", "V4", "Len - @'D:\\Lib\\Base.par'!'2'"),
    ];
    let rail = doc(2, "C:\\Work\\Rail.par", DocumentKind::Part, &rail);
    read(vec![top, post, rail])
}

fn request(name: Option<&str>, formula: Option<&str>) -> DrivesRequest {
    DrivesRequest::new(&DrivesArgs {
        name: name.map(str::to_owned),
        formula: formula.map(str::to_owned),
        ..DrivesArgs::default()
    })
    .unwrap()
}

/// The answer for `name` and `formula` on [`model`].
fn render(name: Option<&str>, formula: Option<&str>) -> Result<String, String> {
    text(&model(), &request(name, formula), BIG)
}

/// `out` holds `part`.
fn has(out: &str, part: &str) {
    assert!(out.contains(part), "missing: {part}\n--- in:\n{out}");
}

#[test]
fn the_overview_puts_loops_first_and_hides_full_paths() {
    let out = render(None, None).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "What drives what among the variables and dimensions of 3 open documents."
    );
    assert!(lines[1].starts_with("LOOPS: 1 found. A loop across files is an error"), "{out}");
    has(lines[1], "Solid Edge reports nothing");
    has(lines[1], "shrink towards zero");
    assert_eq!(
        lines[3],
        "- Loop 1 across 2 files, 2 entries take part: Top.asm: A1_Width -> Post.par: REF_W -> \
         Top.asm: A1_Width"
    );
    has(
        &out,
        "- Top.asm (assembly), the asked document: 2 entries, 1 with a formula, 1 linking to \
         another file\n",
    );
    has(
        &out,
        "Inputs (no formula, used by others; most used first):\n- Top.asm: Width = 0.5 \
         (distance), used by 1\n",
    );
    has(&out, "- Base.par, system name V2 (not open) is used by 1 entry.\n");
    assert!(!out.contains("C:\\"), "{out}");
    assert!(!out.contains("D:\\"), "{out}");
    assert!(!out.contains("partial"), "{out}");
}

#[test]
fn a_formula_names_only_the_file_of_its_link() {
    let out = render(Some("Width"), None).unwrap();
    has(&out, "formula \"Len - @'Base.par'!'2'\"");
    assert!(!out.contains("D:\\"), "{out}");
}

#[test]
fn full_paths_are_shown_when_asked() {
    let mut req = request(None, None);
    req.paths = true;
    let out = text(&model(), &req, BIG).unwrap();
    has(&out, "C:\\Work\\Top.asm: A1_Width -> C:\\Work\\Post.par: REF_W");
    has(&out, "D:\\Lib\\Base.par, system name V2");
}

#[test]
fn a_loop_inside_one_document_is_still_printed() {
    let entries = [("A", "V1", "B"), ("B", "V2", "A")];
    let r = read(vec![doc(0, "C:\\W\\A.par", DocumentKind::Part, &entries)]);
    let out = text(&r, &request(None, None), BIG).unwrap();
    has(
        &out,
        "- Loop 1 inside one document (Solid Edge refuses such a loop, so it should not occur), \
         2 entries take part: A.par: A -> A.par: B -> A.par: A\n",
    );
}

#[test]
fn a_file_level_two_way_link_is_no_loop_and_warns_by_direction() {
    let top = [("Width", "V1", ""), ("PostH", "V2", "@'C:\\W\\Post.par'!'B'")];
    let mut top = doc(0, "C:\\W\\Top.asm", DocumentKind::Assembly, &top);
    top.children = Some(crate::backend::drives::Children {
        files: vec!["C:\\W\\Post.par".to_owned()],
        total: 1,
    });
    let post = [("REF_W", "V10", "@'C:\\W\\Top.asm'!'1'"), ("Height", "V11", "")];
    let post = doc(1, "C:\\W\\Post.par", DocumentKind::Part, &post);
    let out = text(&read(vec![top, post]), &request(None, None), BIG).unwrap();
    has(&out, "Loops: none found.\n");
    has(
        &out,
        "- Top.asm: PostH follows Post.par: Height, against the usual direction (Top.asm \
         contains that file).\n",
    );
}

#[test]
fn two_files_of_one_name_are_told_apart() {
    let r = read(vec![
        doc(0, "C:\\A\\Post.par", DocumentKind::Part, &[("P", "V1", "")]),
        doc(1, "C:\\B\\Post.par", DocumentKind::Part, &[("Q", "V2", "@'C:\\A\\Post.par'!'1'")]),
    ]);
    let out = text(&r, &request(None, None), BIG).unwrap();
    has(&out, "- Post.par (document 1): P = 0.5 (distance), used by 1");
    has(&out, "- Post.par (document 2) (part)");
}

#[test]
fn a_partial_read_says_a_loop_could_be_missed() {
    let mut r = model();
    r.open = 5;
    r.stopped = Some(Stop::Time);
    r.documents[2].state = TableState::Gone;
    r.documents[2].entries.clear();
    let out = text(&r, &request(None, None), BIG).unwrap();
    has(&out, "The read stopped at the time limit after 3 of the 5 open documents.");
    has(&out, "a loop could be missed, and Solid Edge will not catch a loop across files either");
    has(&out, "- Rail.par (part): went away while it was read (closed?)\n");
}

#[test]
fn a_name_shows_its_loop_and_both_trees() {
    let out = render(Some("a1_width"), None).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "Top.asm: A1_Width = 0.5 (distance); formula \"@'Post.par'!'10' * 2\"");
    assert!(
        lines[1].starts_with(
            "LOOP: it is in a loop across 2 files: Top.asm: A1_Width -> Post.par: REF_W -> \
             Top.asm: A1_Width."
        ),
        "{out}"
    );
    has(&out, "What drives it (what its formula uses), 3 level(s):\n- Top.asm: A1_Width");
    has(&out, "\n    - Top.asm: A1_Width (shown above)\n");
    has(&out, "What follows it (whose formulas use it), 3 level(s):\n");
}

#[test]
fn the_check_says_solid_edge_would_accept_a_loop_across_files() {
    let out = render(Some("Width"), Some("@'C:\\Work\\Rail.par'!'4' + Depth")).unwrap();
    has(&out, "Loops: it is in none.\n");
    has(
        &out,
        "CHECK: Giving Top.asm: Width the formula \"@'Rail.par'!'4' + Depth\" would close a loop \
         across 2 files: Top.asm: Width -> Rail.par: Cut -> Rail.par: Len -> Top.asm: Width. \
         Solid Edge would accept it without a word",
    );
    has(&out, "Names its table does not have: Depth");
    let out = render(Some("Width"), Some("2 * 1")).unwrap();
    has(&out, "Check: Giving Top.asm: Width the formula \"2 * 1\" closes no loop.\n");
    let out = render(Some("Width"), Some("Width + 1")).unwrap();
    has(
        &out,
        "would close a loop inside one document: Top.asm: Width -> Top.asm: Width. Solid Edge \
         refuses",
    );
}

#[test]
fn a_link_older_than_its_source_is_marked() {
    let mut r = model();
    r.documents[0].entries[0].value = Some(0.75);
    let out = text(&r, &request(None, None), BIG).unwrap();
    has(&out, "- Rail.par: Len = 0.5 (distance); formula \"@'Top.asm'!'1'\"; not updated yet");
}

#[test]
fn unknown_names_and_bad_requests_are_errors() {
    let err = render(Some("Nope"), None).unwrap_err();
    has(&err, "No variable or dimension named \"Nope\" in \"Top.asm\" (2 entries read).");
    let mut r = model();
    r.documents[0].focus = false;
    let err = text(&r, &request(Some("Width"), None), BIG).unwrap_err();
    assert!(err.starts_with("No document is active"), "{err}");
    let args = DrivesArgs { formula: Some("1".to_owned()), ..DrivesArgs::default() };
    has(&DrivesRequest::new(&args).unwrap_err(), "`formula` needs `name`");
    let args = DrivesArgs {
        name: Some("W".to_owned()),
        formula: Some(" ".to_owned()),
        ..DrivesArgs::default()
    };
    has(&DrivesRequest::new(&args).unwrap_err(), "blank");
    let args = DrivesArgs { name: Some("W".repeat(300)), ..DrivesArgs::default() };
    has(&DrivesRequest::new(&args).unwrap_err(), "256-byte limit");
    let args = DrivesArgs { depth: Some(99), limit: Some(0), ..DrivesArgs::default() };
    let req = DrivesRequest::new(&args).unwrap();
    assert_eq!((req.depth, req.limit), (10, 1));
}

/// Hub.par (asked): `Mid` uses `A` and `C`, and both use `Mid`; `Root` uses twenty
/// variables that each use the same forty inputs, and twelve variables follow `Root`.
fn hub() -> DrivesRead {
    let mut rows: Vec<(String, String, String)> = vec![
        ("A".to_owned(), "V1".to_owned(), "Mid".to_owned()),
        ("Mid".to_owned(), "V2".to_owned(), "A + C".to_owned()),
        ("C".to_owned(), "V3".to_owned(), "Mid".to_owned()),
    ];
    let inputs: Vec<String> = (0..40).map(|i| format!("In{i}")).collect();
    rows.extend(inputs.iter().map(|n| (n.clone(), format!("VI{n}"), String::new())));
    let uses: Vec<String> = (0..20).map(|i| format!("Use{i}")).collect();
    rows.extend(uses.iter().map(|n| (n.clone(), format!("VU{n}"), inputs.join(" + "))));
    rows.push(("Root".to_owned(), "V9".to_owned(), uses.join(" + ")));
    rows.extend((0..12).map(|i| (format!("After{i}"), format!("VA{i}"), "Root".to_owned())));
    let rows: Vec<E<'_>> =
        rows.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
    let mut hub = doc(0, "C:\\Work\\Hub.par", DocumentKind::Part, &rows);
    hub.focus = true;
    read(vec![hub])
}

#[test]
fn the_loop_shown_runs_through_the_entry_asked_for() {
    let out = text(&hub(), &request(Some("C"), None), BIG).unwrap();
    has(&out, "Hub.par: C -> Hub.par: Mid -> Hub.par: C.");
}

#[test]
fn a_large_tree_up_leaves_room_for_the_tree_down() {
    let out = text(&hub(), &request(Some("Root"), None), BIG).unwrap();
    has(&out, "What follows it (whose formulas use it), 3 level(s):\n");
    has(&out, "Hub.par: After11");
    has(&out, "(this tree was cut at `limit` lines)");
    assert!(!out.contains("more lines not shown"), "{out}");
}

#[test]
fn a_doubtful_entry_is_named_in_the_partial_note() {
    let mut read = model();
    read.documents[1].doubtful = 1;
    let out = text(&read, &request(None, None), BIG).unwrap();
    has(&out, "1 entries have a name or formula that was not read whole");
    has(&out, "a loop could be missed");
}

#[test]
fn the_limit_cuts_lines_and_says_so() {
    let mut req = request(None, None);
    req.limit = 2;
    let out = text(&model(), &req, BIG).unwrap();
    has(&out, "more lines not shown; call again with a larger `limit`");
}

#[test]
fn no_open_documents() {
    let out = text(&DrivesRead::default(), &request(None, None), BIG).unwrap();
    assert_eq!(out, "No documents are open in Solid Edge.\n");
}
