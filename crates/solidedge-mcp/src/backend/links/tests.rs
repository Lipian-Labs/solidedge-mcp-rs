// SPDX-License-Identifier: MIT OR Apache-2.0
//! The pure rules of the link tools: members, extensions, how a `from` names a link, and which
//! changes are refused before anything is written. Names and paths are invented.

use super::*;

fn links(names: &[&str]) -> Vec<Option<String>> {
    names.iter().map(|n| Some((*n).to_owned())).collect()
}

fn change(from: &str, to: &str) -> ChangeRequest {
    ChangeRequest { from: from.to_owned(), to: to.to_owned() }
}

const FILE: &str = r"C:\Copy\Top.asm";

#[test]
fn members_are_split_only_after_a_known_extension() {
    assert_eq!(split_member(r"C:\x\a.par!Member1"), (r"C:\x\a.par", Some("Member1")));
    assert_eq!(split_member(r"C:\x\a.PAR!M!2"), (r"C:\x\a.PAR", Some("M!2")));
    assert_eq!(split_member(r"C:\x!y\a.asm"), (r"C:\x!y\a.asm", None));
    assert_eq!(split_member(r"C:\x\wow!.par"), (r"C:\x\wow!.par", None));
    assert_eq!(split_member("plain.dft"), ("plain.dft", None));
}

#[test]
fn extensions_are_lower_case_and_need_a_stem() {
    assert_eq!(extension(r"C:\x\A.PAR").as_deref(), Some("par"));
    assert_eq!(extension(r"C:\x.y\file"), None);
    assert_eq!(extension(r"C:\x\.par"), None);
    assert_eq!(last_part(r"C:\x\a.par"), "a.par");
}

#[test]
fn a_from_names_links_by_full_name_path_or_file_name() {
    let all = links(&[
        r"C:\Orig\Bracket.par",
        r"C:\Orig\Bolt.par!M6",
        r"C:\Orig\Bolt.par!M8",
        r"C:\Lib\Plate.psm",
    ]);
    assert_eq!(match_link(r"c:\orig\bracket.PAR", &all), [0]);
    assert_eq!(match_link(r"C:\Orig\Bolt.par!M8", &all), [2]);
    assert_eq!(match_link(r"C:\Orig\Bolt.par", &all), [1, 2]);
    assert_eq!(match_link("plate.psm", &all), [3]);
    assert_eq!(match_link("Bolt.par!M6", &all), [1]);
    assert_eq!(match_link("Bolt.par", &all), [1, 2]);
    assert_eq!(match_link(" Bracket.par ", &all), [0]);
    assert!(match_link("Nut.par", &all).is_empty());
    assert!(match_link(r"C:\Other\Bracket.par", &all).is_empty());
}

#[test]
fn good_changes_are_planned_in_order() {
    let all = links(&[r"C:\Orig\Bracket.par", r"C:\Orig\Plate.psm"]);
    let planned = plan_changes(
        FILE,
        &all,
        &[
            change("Plate.psm", r"C:\Copy\Plate.psm"),
            change(r"C:\Orig\Bracket.par", r"C:\Copy\Bracket.par"),
        ],
    )
    .unwrap();
    assert_eq!(
        planned,
        [
            Planned {
                index: 1,
                old: r"C:\Orig\Plate.psm".to_owned(),
                to: r"C:\Copy\Plate.psm".to_owned()
            },
            Planned {
                index: 0,
                old: r"C:\Orig\Bracket.par".to_owned(),
                to: r"C:\Copy\Bracket.par".to_owned()
            },
        ]
    );
}

#[test]
fn every_bad_change_is_refused_with_its_reason() {
    let all = links(&[
        r"C:\Orig\Bracket.par",
        r"C:\Orig\Bolt.par!M6",
        r"C:\Orig\Bolt.par!M8",
        r"C:\Orig\Plate.psm",
    ]);
    let reasons = plan_changes(
        FILE,
        &all,
        &[
            change("Nut.par", r"C:\Copy\Nut.par"),
            change("Bolt.par", r"C:\Copy\Bolt.par"),
            change("Plate.psm", r"C:\Copy\Plate.par"),
            change("Bracket.par", FILE),
            change(r"C:\Orig\Bracket.par", r"C:\Orig\Bracket.par"),
        ],
    )
    .unwrap_err();
    assert_eq!(reasons.len(), 5, "{reasons:#?}");
    assert!(reasons[0].contains("names none"), "{}", reasons[0]);
    assert!(reasons[1].contains("names 2 links") && reasons[1].contains("Bolt.par!M8"));
    assert!(reasons[2].contains("another extension") && reasons[2].contains(".psm"));
    assert!(reasons[3].contains("another extension"), "an .asm is not a .par: {}", reasons[3]);
    assert!(reasons[4].contains("already leads"), "{}", reasons[4]);
}

#[test]
fn a_link_to_the_file_itself_and_a_link_named_twice_are_refused() {
    let all = links(&[r"C:\Orig\Sub.asm", r"C:\Orig\Bracket.par"]);
    let reasons = plan_changes(
        FILE,
        &all,
        &[
            change("Sub.asm", FILE),
            change("Bracket.par", r"C:\Copy\A.par"),
            change(r"C:\Orig\Bracket.par", r"C:\Copy\B.par"),
        ],
    )
    .unwrap_err();
    assert_eq!(reasons.len(), 2, "{reasons:#?}");
    assert!(reasons[0].contains("the file itself"), "{}", reasons[0]);
    assert!(reasons[1].contains("Two changes"), "{}", reasons[1]);
}

#[test]
fn chains_and_swaps_are_refused() {
    let all = links(&[r"C:\Copy\A.par", r"C:\Copy\B.par"]);
    let reasons = plan_changes(
        FILE,
        &all,
        &[change("A.par", r"C:\Copy\B.par"), change("B.par", r"C:\Copy\A.par")],
    )
    .unwrap_err();
    assert_eq!(reasons.len(), 2, "{reasons:#?}");
    assert!(reasons.iter().all(|r| r.contains("chains and swaps")));
}

#[test]
fn odd_characters_in_names_are_shown_escaped() {
    let all = links(&[r"C:\Orig\A.par"]);
    let reasons = plan_changes(FILE, &all, &[change("Bad\u{202E}.par", r"C:\x.par")]).unwrap_err();
    assert!(reasons[0].contains("\\u{202e}"), "{}", reasons[0]);
}

#[test]
fn links_are_counted_by_full_name() {
    let all = vec![Some(r"C:\a.par".to_owned()), None, Some(r"c:\A.PAR".to_owned())];
    assert_eq!(count_of(&all, r"C:\a.par"), 2);
    assert_eq!(count_of(&all, r"C:\b.par"), 0);
}
