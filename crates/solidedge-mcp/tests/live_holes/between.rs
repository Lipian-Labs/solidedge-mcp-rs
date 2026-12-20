// SPDX-License-Identifier: MIT OR Apache-2.0
//! The from/to form of `se_hole` end to end, against the stand-in of `live_holes.rs` (issue
//! 108): `from_plane` and `to_plane` arrive as one extent, the dry run and the answer name the
//! planes and no side and say that no volume is calculated, and a plane alone, a `side`, a
//! second extent, a plane the session did not make or a counterbore that does not start on
//! its `plane` are refused with nothing sent.

use solidedge_mcp::backend::PlaneParent;

use super::*;

/// What the texts of a from/to hole say in place of a calculated volume.
const NO_CALCULATED: &str = "A hole between two planes is as long as the distance between them \
    where it meets material, which is not read here, so no volume is calculated to compare with.";

#[tokio::test]
async fn a_from_to_hole_arrives_as_its_own_extent_and_is_named_in_the_texts() {
    for (dry_run, opening) in [
        (
            true,
            "Dry run: doc-1 would get 1 simple hole(s) of diameter 6 mm, from reference plane 3 \
             to reference plane 2 on reference plane 1, at (10 mm, 5 mm).",
        ),
        (
            false,
            "Placed 1 simple hole(s) of diameter 6 mm, from reference plane 3 to reference plane \
             2 in doc-1 on reference plane 1 (\"Top\").",
        ),
    ] {
        let backend = seeded();
        let client = connect(Mode::Full, Arc::clone(&backend)).await;
        let args = hole(json!({"from_plane": 3, "to_plane": 2, "dry_run": dry_run}));
        let text = answer(&client, args, false).await;
        assert!(text.starts_with(opening), "{opening}: {text}");
        assert!(text.contains(NO_CALCULATED), "{text}");
        assert!(!text.contains("into its"), "{text}");
        let extents: Vec<HoleExtent> = sent(&backend).iter().map(|s| s.shape.extent).collect();
        let (from, to) = (PlaneParent::Base(3), PlaneParent::Base(2));
        let expected = if dry_run { Vec::new() } else { vec![HoleExtent::FromTo { from, to }] };
        assert_eq!(extents, expected, "dry run {dry_run}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_plane_alone_a_side_another_extent_an_unknown_plane_or_a_misplaced_head_is_refused() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (extra, expected) in [
        (json!({"from_plane": 2}), "`from_plane` and `to_plane` go together: give both"),
        (
            json!({"from_plane": 2, "to_plane": 3, "side": "left"}),
            "`side` does not apply between `from_plane` and `to_plane`: the hole runs",
        ),
        (json!({"from_plane": 2, "to_plane": 3, "depth": 10}), "Give only one of `depth`"),
        (json!({"from_plane": 2, "to_plane": 2}), "both name reference plane 2;"),
        (json!({"from_plane": 2, "to_plane": "plane-1"}), "No plane plane-1 was made"),
        (
            json!({"from_plane": 2, "to_plane": 3, "kind": "counterbore",
                   "counterbore_diameter": 10, "counterbore_depth": 3}),
            "A counterbore hole between two planes starts on `plane`, where its head sits",
        ),
    ] {
        let text = answer(&client, hole(extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}
