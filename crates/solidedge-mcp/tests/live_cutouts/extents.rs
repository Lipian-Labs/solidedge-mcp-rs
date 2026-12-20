// SPDX-License-Identifier: MIT OR Apache-2.0
//! The through-next and from/to forms of `se_cut_extrude` end to end, against the stand-in of
//! `live_cutouts.rs`: each arrives as its own extent, the dry run and the answer name it (as
//! for through all), more than one extent, a symmetric side, a side from and to, one plane
//! alone, the same plane twice or a plane not made is refused with nothing sent, and a cutout
//! the backend deleted again is an error result.

use solidedge_mcp::backend::PlaneParent;

use super::*;

/// The refusal of more than one extent.
const SEVERAL: &str = "Give only one of `distance`, `through_all: true`, `through_next: true` \
    and `from_plane` with `to_plane`.";

/// `se_cut_extrude` on sketch-2 of doc-1, with `extra` added.
fn cut(extra: Value) -> (&'static str, Value) {
    let mut args = json!({"document": "doc-1", "sketch": "sketch-2"});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    ("se_cut_extrude", args)
}

/// The extents and sides the stand-in saw.
fn sent(backend: &StandIn) -> Vec<(CutExtent, Side)> {
    backend.0.lock().unwrap().extrudes.iter().map(|s| (s.extent, s.side)).collect()
}

#[tokio::test]
async fn a_through_cut_arrives_as_its_own_extent_and_is_named_in_the_texts() {
    for (extra, extent, dry, done) in [
        (
            json!({"through_next": true, "side": "left"}),
            CutExtent::ThroughNext,
            "Dry run: sketch-2 would cut through next to the left side in doc-1. Material must \
             lie ahead of the profile on that side; a dry run cannot check that.",
            "Extruded cutout in doc-1 through ExtrudedCutouts.AddThroughNext.\nFeature list: 2 \
             entries before, 3 after.\nExtent: through next (ExtentType 14 read back).\n",
        ),
        (
            json!({"through_all": true, "side": "left"}),
            CutExtent::ThroughAll,
            "Dry run: sketch-2 would cut through all to the left side in doc-1. Material must \
             lie ahead of the profile on that side; a dry run cannot check that.",
            "Extruded cutout in doc-1 through ExtrudedCutouts.AddThroughAll.\nFeature list: 2 \
             entries before, 3 after.\nExtent: through all (ExtentType 16 read back).\n",
        ),
    ] {
        for dry_run in [true, false] {
            let backend = seeded();
            let client = connect(Mode::Full, Arc::clone(&backend)).await;
            let (tool, mut args) = cut(extra.clone());
            args["dry_run"] = json!(dry_run);
            let text = answer(&client, (tool, args), false).await;
            let opening = if dry_run { dry } else { done };
            assert!(text.starts_with(opening), "{opening}: {text}");
            let removed = text.contains("Volume removed: 5.000000e-6 m^3 (0.305119 in^3).");
            assert_eq!(removed, !dry_run, "{text}");
            let expected = if dry_run { Vec::new() } else { vec![(extent, Side::Left)] };
            assert_eq!(sent(&backend), expected, "dry run {dry_run}");
            client.cancel().await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_from_to_cut_arrives_with_its_two_planes_and_is_named_in_the_texts() {
    let between = CutExtent::FromTo { from: PlaneParent::Base(2), to: PlaneParent::Base(1) };
    let dry = "Dry run: sketch-2 would cut from reference plane 2 to reference plane 1 in doc-1. \
               Material must lie between the two planes where the profile reaches; a dry run \
               cannot check that.";
    let done = "Extruded cutout in doc-1 through ExtrudedCutouts.AddFromTo.\nFeature list: 2 \
                entries before, 3 after.\nExtent: from and to (ExtentType 15 read back).\n";
    for dry_run in [true, false] {
        let backend = seeded();
        let client = connect(Mode::Full, Arc::clone(&backend)).await;
        let (tool, mut args) = cut(json!({"from_plane": 2, "to_plane": 1}));
        args["dry_run"] = json!(dry_run);
        let text = answer(&client, (tool, args), false).await;
        let opening = if dry_run { dry } else { done };
        assert!(text.starts_with(opening), "{opening}: {text}");
        let expected = if dry_run { Vec::new() } else { vec![(between, Side::Right)] };
        assert_eq!(sent(&backend), expected, "dry run {dry_run}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_finite_cut_names_no_extent() {
    let client = connect(Mode::Full, seeded()).await;
    let text = answer(&client, cut(json!({"distance": 2, "units": "mm"})), false).await;
    assert!(text.contains("through ExtrudedCutouts.AddFinite."), "{text}");
    assert!(!text.contains("Extent:"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn more_than_one_extent_and_a_symmetric_through_next_cut_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (extra, expected) in [
        (json!({"distance": 5, "units": "mm", "through_next": true}), SEVERAL),
        (json!({"through_all": true, "through_next": true}), SEVERAL),
        (json!({"distance": 5, "units": "mm", "through_all": true, "through_next": true}), SEVERAL),
        (
            json!({"through_next": false}),
            "Give the cut depth as `distance` with `units`, or `through_all: true`, or \
             `through_next: true`, or `from_plane` with `to_plane`.",
        ),
        (json!({"through_next": true, "from_plane": 1, "to_plane": 2}), SEVERAL),
        (
            json!({"from_plane": 1}),
            "`from_plane` and `to_plane` go together: give both, the two planes the feature \
             runs between.",
        ),
        (
            json!({"from_plane": 2, "to_plane": 2}),
            "`from_plane` and `to_plane` both name reference plane 2;",
        ),
        (
            json!({"from_plane": 1, "to_plane": "plane-1"}),
            "No plane plane-1 was made in this session (known: none).",
        ),
        (
            json!({"from_plane": 1, "to_plane": 2, "side": "right"}),
            "`side` does not apply between `from_plane` and `to_plane`",
        ),
        (
            json!({"through_next": true, "side": "symmetric"}),
            "A through-next cut goes to one side only",
        ),
    ] {
        let text = answer(&client, cut(extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_cutout_deleted_again_is_an_error_result() {
    let deleted = "Solid Edge made the through next cutout with no error, but it failed (its \
                   status reads failed): nothing lies ahead of the profile on its left side (try \
                   the other `side`), so it was deleted again. The sketch was not changed";
    let backend = seeded();
    backend.0.lock().unwrap().fail = Some(BackendError::Failed { cause: deleted.to_owned() });
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let asked = cut(json!({"through_next": true, "side": "left"}));
    let text = answer(&client, asked, true).await;
    assert!(text.contains(deleted), "{text}");
    assert!(!text.contains("still in the feature list"), "{text}");
    assert_eq!(calls(&backend), ["cut_extrude"]);
    client.cancel().await.unwrap();
}
