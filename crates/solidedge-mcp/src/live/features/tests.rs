// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_features` text, written out by hand. Names are invented; the type numbers are the type
//! libraries' (see `backend/selection.rs`).

use super::*;
use crate::backend::DocumentKind;
use crate::backend::properties::{DocumentHeader, Text};

fn widget() -> DocumentHeader {
    DocumentHeader { name: Some("Widget.par".to_owned()), kind: Some(DocumentKind::Part) }
}

fn feature(position: usize, name: &str, type_number: i64) -> FeatureInfo {
    FeatureInfo {
        position,
        read: true,
        name: Some(Text::new(name)),
        type_number: Some(type_number),
        status: Some(FeatureStatus::Ok),
        suppressed: Some(false),
        mode: Some(ModelingMode::Ordered),
    }
}

fn plain(position: usize, name: &str, type_number: i64) -> FeatureInfo {
    FeatureInfo {
        status: None,
        suppressed: None,
        mode: None,
        ..feature(position, name, type_number)
    }
}

fn unread(position: usize) -> FeatureInfo {
    FeatureInfo { position, ..FeatureInfo::default() }
}

fn read(total: usize, offset: usize, items: Vec<FeatureInfo>) -> DocumentRead<FeatureList> {
    let unreadable = items.iter().filter(|i| !i.read).count();
    DocumentRead::Read {
        document: widget(),
        data: FeatureList { total, offset, items, unreadable },
    }
}

#[test]
fn the_feature_list_with_its_flags() {
    let list = read(
        7,
        0,
        vec![
            plain(0, "Base", 732_824_896),
            plain(1, "Sketch 1", 1_689_979_564),
            feature(2, "Extrude 1", 462_094_706),
            FeatureInfo { suppressed: Some(true), ..feature(3, "Cut 1", 462_094_714) },
            FeatureInfo {
                status: Some(FeatureStatus::Failed),
                mode: Some(ModelingMode::Synchronous),
                ..feature(4, "Hole 1", 462_094_722)
            },
            FeatureInfo {
                status: Some(FeatureStatus::Warned),
                ..feature(5, "Round 1", 462_094_738)
            },
            FeatureInfo {
                status: Some(FeatureStatus::RolledBack),
                ..feature(6, "Thing 1", 12_345)
            },
        ],
    );
    assert_eq!(
        features(&list, 24_000).unwrap(),
        "Features of \"Widget.par\" (part): 7 in tree order\n\
         - 1 \"Base\": reference plane\n\
         - 2 \"Sketch 1\": sketch\n\
         - 3 \"Extrude 1\": extruded protrusion\n\
         - 4 \"Cut 1\": extruded cutout, suppressed\n\
         - 5 \"Hole 1\": hole, failed, synchronous\n\
         - 6 \"Round 1\": round, warning\n\
         - 7 \"Thing 1\": object type 12345, rolled back\n\
         2 entries shown did not answer a status (failed, warning, rolled back and suppressed are \
         shown only when answered).\n\
         \"object type N\" is a type number this server has no word for; se_api_enum with \
         `value` set to it names the constant.\n"
    );
}

#[test]
fn odd_statuses_and_modes_are_shown_raw() {
    let list = read(
        2,
        0,
        vec![
            FeatureInfo {
                status: Some(FeatureStatus::Suppressed),
                suppressed: None,
                ..feature(0, "Cut 2", 462_094_714)
            },
            FeatureInfo {
                status: Some(FeatureStatus::Other(5)),
                mode: Some(ModelingMode::Other(9)),
                name: None,
                type_number: None,
                ..feature(1, "", 0)
            },
        ],
    );
    assert_eq!(
        features(&list, 24_000).unwrap(),
        "Features of \"Widget.par\" (part): 2 in tree order\n\
         - 1 \"Cut 2\": extruded cutout, suppressed\n\
         - 2 (name unknown): type unknown, status 5, modeling mode 9\n"
    );
}

#[test]
fn empty_past_the_end_and_a_window() {
    assert_eq!(
        features(&read(0, 0, vec![]), 24_000).unwrap(),
        "\"Widget.par\" (part) has no features in its feature list.\n"
    );
    assert_eq!(
        features(&read(3, 7, vec![]), 24_000).unwrap(),
        "\"Widget.par\" (part) has 3 features; none at offset 7 (offsets run from 0 to 2).\n"
    );
    let window = read(10, 2, vec![feature(2, "Extrude 1", 462_094_706)]);
    assert_eq!(
        features(&window, 24_000).unwrap(),
        "Features of \"Widget.par\" (part): 10 in tree order; feature 3 (offset 2)\n\
         - 3 \"Extrude 1\": extruded protrusion\n\
         More: features 4 to 10 are not shown; call again with offset=3.\n"
    );
}

#[test]
fn unreadable_features_keep_their_place_and_an_all_unreadable_window_goes_on() {
    let window = read(6, 2, vec![unread(2), unread(3)]);
    assert_eq!(
        features(&window, 24_000).unwrap(),
        "Features of \"Widget.par\" (part): 6 in tree order; features 3 to 4 (offset 2)\n\
         - 3 (Solid Edge did not return this feature)\n\
         - 4 (Solid Edge did not return this feature)\n\
         More: features 5 to 6 are not shown; call again with offset=4.\n\
         2 features shown could not be read; each keeps its place.\n"
    );
}

#[test]
fn a_page_cut_by_the_size_cap_goes_on_after_the_last_row_shown() {
    let items: Vec<FeatureInfo> =
        (0..1000).map(|i| feature(i, &format!("{i:04}{}", "F".repeat(200)), 462_094_706)).collect();
    let text = features(&read(1000, 0, items), 24_000).unwrap();
    assert!(text.chars().count() <= 24_000);
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 50 && rows < 1000, "{rows}");
    assert!(
        text.ends_with(&format!(
            "More: features {} to 1000 are not shown (this answer reached its size limit); call \
             again with offset={rows}.\n",
            rows + 1
        )),
        "{text}"
    );
}

#[test]
fn an_assembly_or_a_synchronous_part_is_the_wrong_kind() {
    for (name, kind, label) in [
        ("Frame.asm", DocumentKind::Assembly, "assembly"),
        ("Sync.par", DocumentKind::SynchronousPart, "synchronous part"),
    ] {
        let wrong = DocumentRead::WrongKind {
            document: DocumentHeader { name: Some(name.to_owned()), kind: Some(kind) },
        };
        assert_eq!(
            features(&wrong, 24_000).unwrap_err(),
            format!(
                "\"{name}\" ({label}) cannot be read by se_features: it reads part and sheet \
                 metal documents (their ordered feature list; synchronous part and sheet metal \
                 documents are not read)."
            )
        );
    }
}
