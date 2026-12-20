// SPDX-License-Identifier: MIT OR Apache-2.0
//! The through-next form of `se_hole` end to end, against the stand-in of `live_holes.rs`:
//! `through_next: true` arrives as its own extent, the dry run and the answer name it and say
//! that no volume is calculated, and more than one extent is refused with nothing sent.

use super::*;

/// What the texts of a through-next hole say in place of a calculated volume.
const NO_CALCULATED: &str = "A through-next hole is as long as the way to the next face of the \
    body, so no volume is calculated to compare with.";

#[tokio::test]
async fn a_through_next_hole_arrives_as_its_own_extent_and_is_named_in_the_texts() {
    for (dry_run, opening) in [
        (
            true,
            "Dry run: doc-1 would get 1 simple hole(s) of diameter 6 mm, through to the next \
             face on reference plane 1, into its right side, at (10 mm, 5 mm).",
        ),
        (
            false,
            "Placed 1 simple hole(s) of diameter 6 mm, through to the next face in doc-1 on \
             reference plane 1 (\"Top\"), into its right side.",
        ),
    ] {
        let backend = seeded();
        let client = connect(Mode::Full, Arc::clone(&backend)).await;
        let args = hole(json!({"through_next": true, "dry_run": dry_run}));
        let text = answer(&client, args, false).await;
        assert!(text.starts_with(opening), "{opening}: {text}");
        assert!(text.contains(NO_CALCULATED), "{text}");
        assert!(!text.contains("only partly met material"), "{text}");
        let extents: Vec<HoleExtent> = sent(&backend).iter().map(|s| s.shape.extent).collect();
        let expected = if dry_run { Vec::new() } else { vec![HoleExtent::ThroughNext] };
        assert_eq!(extents, expected, "dry run {dry_run}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn more_than_one_extent_and_a_v_bottom_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let several = "Give only one of `depth`, `through_all: true`, `through_next: true` and \
                   `from_plane` with `to_plane`.";
    for (extra, expected) in [
        (json!({"depth": 10, "through_next": true}), several),
        (json!({"through_all": true, "through_next": true}), several),
        (json!({"depth": 10, "through_all": true, "through_next": true}), several),
        (json!({"through_next": false}), "or `through_all: true`, or `through_next: true`, or"),
        (json!({"through_next": true, "bottom_angle": 118}), "`bottom_angle` is for a hole with"),
    ] {
        let text = answer(&client, hole(extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}
