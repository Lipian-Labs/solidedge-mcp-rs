// SPDX-License-Identifier: MIT OR Apache-2.0
//! The link tools' arguments, checks and text, on a scripted file system and hand-made trees.
//! Paths are invented.

use std::time::Duration;

use super::*;
use crate::backend::links::paths::tests::FakeFiles;
use crate::backend::links::{
    ChangeDone, LinkInfo, LinkTree, Planned, RepointDone, RepointOutcome, STATUS_NOT_FOUND,
    WalkStats, WalkStop,
};

const TOP: &str = r"C:\Copy\Top.asm";

fn disk() -> FakeFiles {
    FakeFiles::default()
        .dir(r"C:\Copy")
        .file(TOP)
        .file(r"C:\Copy\Bracket.par")
        .file(r"C:\Copy\Plate.psm")
}

fn args(file: &str) -> LinksArgs {
    LinksArgs { file: file.to_owned(), ..LinksArgs::default() }
}

fn change(from: &str, to: &str) -> ChangeArg {
    ChangeArg { from: from.to_owned(), to: to.to_owned() }
}

fn repoint(changes: Vec<ChangeArg>) -> RepointArgs {
    RepointArgs {
        file: TOP.to_owned(),
        folder: r"C:\Copy".to_owned(),
        changes,
        apply: None,
    }
}

#[test]
fn links_arguments_get_defaults_and_limits() {
    let files = disk();
    let request = prepare_links(&args(r"c:\copy\top.asm"), &files).unwrap();
    assert_eq!(
        request,
        LinksRequest {
            file: TOP.to_owned(),
            depth: 1,
            folder: None,
            max_files: FILE_LIMIT.0.saturating_add(1),
            max_time: MAX_WALK_TIME,
        }
    );
    let wide = LinksArgs {
        depth: Some(99),
        limit: Some(99_999),
        folder: Some(r" C:\Copy ".to_owned()),
        ..args(TOP)
    };
    let request = prepare_links(&wide, &files).unwrap();
    assert_eq!((request.depth, request.max_files), (MAX_DEPTH, FILE_LIMIT.1.saturating_add(1)));
    assert_eq!(request.folder.as_deref(), Some(r"C:\Copy"));
    assert!(prepare_links(&args(r"Top.asm"), &files).unwrap_err().contains("absolute"));
    assert!(prepare_links(&args(r"C:\Copy\No.asm"), &files).unwrap_err().contains("not exist"));
    let bad_folder = LinksArgs { folder: Some(r"C:\Nowhere".to_owned()), ..args(TOP) };
    assert!(prepare_links(&bad_folder, &files).is_err());
}

#[test]
fn repoint_arguments_are_checked_whole() {
    let files = disk();
    let one = repoint(vec![change(" Bracket.par ", r"c:\copy\bracket.par")]);
    let spec = prepare_repoint(&one, &files).unwrap();
    assert_eq!(
        spec,
        RepointSpec {
            file: TOP.to_owned(),
            folder: r"C:\Copy".to_owned(),
            changes: vec![ChangeRequest {
                from: "Bracket.par".to_owned(),
                to: r"C:\Copy\Bracket.par".to_owned()
            }],
            apply: false,
        }
    );
    let none = prepare_repoint(&repoint(Vec::new()), &files).unwrap_err();
    assert!(none.starts_with("Nothing was changed") && none.contains("1 to 200"), "{none}");
    let many = vec![change("a.par", r"C:\Copy\Bracket.par"); MAX_CHANGES.saturating_add(1)];
    assert!(prepare_repoint(&repoint(many), &files).unwrap_err().contains("at most 200"));
    let twice = vec![
        change("Bracket.par", r"C:\Copy\Bracket.par"),
        change("bracket.PAR", r"C:\Copy\Bracket.par"),
        change(" ", r"C:\Copy\Bracket.par"),
    ];
    let text = prepare_repoint(&repoint(twice), &files).unwrap_err();
    assert!(text.contains("given twice") && text.contains("has no `from`"), "{text}");
    let outside = prepare_repoint(&repoint(vec![change("x.par", r"C:\Orig\x.par")]), &files);
    assert!(outside.unwrap_err().contains("does not exist"));
}

fn link(path: &[usize], full: &str, status: i64) -> LinkInfo {
    LinkInfo {
        path: path.to_vec(),
        read: true,
        full_name: Some(full.to_owned()),
        status: Some(status),
        on_disk: Some(status == 0),
        ..LinkInfo::default()
    }
}

fn tree() -> LinkTree {
    let mut outside = link(&[2], r"C:\Orig\Plate.psm", 0);
    outside.outside = true;
    let mut sub = link(&[1], r"C:\Copy\Sub\Sub.asm", 0);
    sub.links = Some(2);
    let mut above = link(&[1, 1], TOP, 0);
    above.shown_above = true;
    LinkTree {
        root: TOP.to_owned(),
        root_status: Some(0),
        root_links: Some(3),
        items: vec![
            sub,
            above,
            outside,
            link(&[3], r"C:\Copy\Gone.par", STATUS_NOT_FOUND),
            LinkInfo { path: vec![4], ..LinkInfo::default() },
        ],
        stop: Some(WalkStop::Files(3)),
        stats: WalkStats { files: 3, calls: 40, elapsed: Duration::from_millis(1500) },
        notes: vec!["Closing the file in Design Manager failed (x).".to_owned()],
    }
}

fn request(depth: usize, folder: Option<&str>) -> LinksRequest {
    LinksRequest {
        file: TOP.to_owned(),
        depth,
        folder: folder.map(str::to_owned),
        max_files: 3,
        max_time: MAX_WALK_TIME,
    }
}

#[test]
fn a_tree_shows_relative_paths_statuses_and_the_trap() {
    let text = tree_text(&tree(), &request(2, Some(r"C:\Copy")), 100_000).unwrap();
    let expected = [
        r#"Links of "C:\Copy\Top.asm", 2 levels."#,
        r#"Paths inside "C:\Copy" are shown relative to it."#,
        "It has 3 links of its own.",
        r#"- 1 "Sub\Sub.asm": found"#,
        r#"  - 1/1 "Top.asm": found (shown above)"#,
        r#"- 2 "C:\Orig\Plate.psm": found, OUTSIDE the folder"#,
        r#"- 3 "Gone.par": NOT FOUND at the link (status 6)"#,
        "- 4 (Design Manager did not return this link)",
        "The walk stopped after 3 files (`limit`, at most 2000); deeper links are not shown.",
        "Totals: 5 links to 2 files; 1 missing; 1 outside the folder; 1 shown above; 1 not \
         returned by Design Manager.",
    ];
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[..expected.len()], expected, "{text}");
    assert!(text.contains("opens the file THERE") && text.contains("ORIGINALS"), "{text}");
    assert!(text.contains("Missing links open nothing"), "{text}");
    assert!(text.contains("Note: Closing the file"), "{text}");
    assert!(text.ends_with(
        "Read 3 files in 1500.0 ms (40 calls to Design Manager); nothing was changed.\n"
    ));
}

#[test]
fn the_last_level_says_what_lies_below_and_no_folder_asks_for_one() {
    let mut tree = tree();
    tree.items.truncate(1);
    tree.stop = None;
    let text = tree_text(&tree, &request(1, None), 100_000).unwrap();
    assert!(text.contains(r#"- 1 "Sub\Sub.asm": found; 2 links below (raise `depth`"#), "{text}");
    assert!(text.contains("Give `folder`"), "{text}");
    assert!(!text.contains("outside the folder"), "{text}");
}

#[test]
fn a_file_that_is_not_a_model_is_an_error() {
    let tree = LinkTree { root: TOP.to_owned(), root_status: Some(6), ..LinkTree::default() };
    let text = tree_text(&tree, &request(1, None), 100_000).unwrap_err();
    assert!(text.contains("status 6") && text.contains("not a Solid Edge model"), "{text}");
}

#[test]
fn a_long_tree_is_cut_with_a_note() {
    let mut tree = tree();
    tree.items = (1..=500).map(|n| link(&[n], &format!(r"C:\Copy\P{n}.par"), 0)).collect();
    let text = tree_text(&tree, &request(1, Some(r"C:\Copy")), 4000).unwrap();
    assert!(text.chars().count() <= 4000);
    assert!(text.contains("reached its size limit after"), "{text}");
}

fn planned(old: &str, to: &str) -> Planned {
    Planned { index: 0, old: old.to_owned(), to: to.to_owned() }
}

fn spec(apply: bool) -> RepointSpec {
    RepointSpec { file: TOP.to_owned(), folder: r"C:\Copy".to_owned(), changes: Vec::new(), apply }
}

#[test]
fn a_dry_run_lists_the_plan() {
    let done = RepointDone {
        outcome: RepointOutcome::DryRun {
            planned: vec![planned(r"C:\Orig\A.par", r"C:\Copy\A.par")],
        },
        notes: Vec::new(),
    };
    let text = repoint_text(&spec(false), &done).unwrap();
    assert!(text.starts_with("Dry run: nothing was written."), "{text}");
    assert!(text.contains(r#"- "C:\Orig\A.par" -> "C:\Copy\A.par""#), "{text}");
    assert!(text.contains("`apply: true`"), "{text}");
}

#[test]
fn applied_changes_give_the_way_back() {
    let made = ChangeDone {
        planned: planned(r"C:\Orig\A.par", r"C:\Copy\A.par"),
        now: Some(r"C:\Copy\A.par".to_owned()),
    };
    let done = RepointDone {
        outcome: RepointOutcome::Applied { done: vec![made], failed: None, not_sent: Vec::new() },
        notes: Vec::new(),
    };
    let text = repoint_text(&spec(true), &done).unwrap();
    assert!(text.starts_with(r#"Changed 1 of 1 link in "C:\Copy\Top.asm""#), "{text}");
    assert!(
        text.contains(r#"[{"from": "C:\\Copy\\A.par", "to": "C:\\Orig\\A.par"}]"#),
        "the way back is JSON: {text}"
    );
}

#[test]
fn a_failure_partway_is_an_error_that_says_what_was_done() {
    let made = ChangeDone {
        planned: planned(r"C:\Orig\A.par", r"C:\Copy\A.par"),
        now: Some(r"C:\Copy\A.par".to_owned()),
    };
    let done = RepointDone {
        outcome: RepointOutcome::Applied {
            done: vec![made],
            failed: Some((planned(r"C:\Orig\B.par", r"C:\Copy\B.par"), "it broke".to_owned())),
            not_sent: vec![planned(r"C:\Orig\C.par", r"C:\Copy\C.par")],
        },
        notes: vec!["alerts".to_owned()],
    };
    let text = repoint_text(&spec(true), &done).unwrap_err();
    assert!(text.starts_with("Changed 1 of 3 links"), "{text}");
    assert!(text.contains(r#"STOPPED at "C:\Orig\B.par" -> "C:\Copy\B.par": it broke."#));
    assert!(text.contains("Not sent (1):") && text.contains(r"C:\Orig\C.par"), "{text}");
    assert!(text.contains("To go back") && text.contains("Note: alerts"), "{text}");
}

#[test]
fn refusals_list_the_links_to_choose_from() {
    let done = RepointDone {
        outcome: RepointOutcome::Refused {
            reasons: vec!["\"x\" names none of the file's links.".to_owned()],
            links: vec![Some(r"C:\Orig\A.par".to_owned()), None],
        },
        notes: Vec::new(),
    };
    let text = repoint_text(&spec(true), &done).unwrap_err();
    assert!(text.starts_with("Nothing was changed:\n- \"x\" names none"), "{text}");
    assert!(text.contains("The file's 2 links:\n- \"C:\\Orig\\A.par\"\n- (Design Manager"));
}
