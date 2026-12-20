// SPDX-License-Identifier: MIT OR Apache-2.0
//! The through-all, through-next and from/to forms of `se_extrude` end to end, against the
//! stand-in of `live_modeling.rs`: each arrives as its own extent, the dry run and the answer
//! name it, more than one extent or a symmetric side is refused with nothing sent, a from/to
//! extrusion takes a made plane and a base plane but not the same plane twice, and a backend
//! error (a feature deleted again, a part without a body) is an error result.

use solidedge_mcp::backend::{MadePlane, PlaneId, PlaneParent};

use super::*;

/// The refusal of more than one extent.
const SEVERAL: &str = "Give only one of `distance`, `through_all: true`, `through_next: true` \
    and `from_plane` with `to_plane`.";

/// `se_extrude`'s arguments on sketch-2 of doc-1, with `extra` added.
fn extrude(extra: Value) -> Value {
    let mut args = json!({"document": "doc-1", "sketch": "sketch-2"});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

/// The extents and sides the stand-in saw.
fn sent(backend: &StandIn) -> Vec<(Extent, Side)> {
    backend.0.lock().unwrap().extrudes.iter().map(|s| (s.extent, s.side)).collect()
}

#[tokio::test]
async fn a_through_extrusion_arrives_as_its_own_extent_and_is_named_in_the_texts() {
    for (extra, extent, dry, done) in [
        (
            json!({"through_next": true, "side": "left"}),
            Extent::ThroughNext,
            "Dry run: sketch-2 would be extruded through next to the left side in doc-1. The \
             part must already have a body, with material ahead of the profile on that side; a \
             dry run cannot check either.",
            "Extruded protrusion in doc-1 through ExtrudedProtrusions.AddThroughNext.\nFeature \
             list: 0 entries before, 1 after.\nExtent: through next (ExtentType 14 read back).\n",
        ),
        (
            json!({"through_all": true, "side": "left"}),
            Extent::ThroughAll,
            "Dry run: sketch-2 would be extruded through all to the left side in doc-1. The \
             part must already have a body, with material ahead of the profile on that side; a \
             dry run cannot check either.",
            "Extruded protrusion in doc-1 through ExtrudedProtrusions.AddThroughAll.\nFeature \
             list: 0 entries before, 1 after.\nExtent: through all (ExtentType 16 read back).\n",
        ),
    ] {
        for dry_run in [true, false] {
            let backend = seeded();
            let server = Arc::clone(&backend) as Arc<dyn Backend>;
            let client = connect("extent", Mode::Full, server).await;
            let mut args = extrude(extra.clone());
            args["dry_run"] = json!(dry_run);
            let text = ok(&client, "se_extrude", args).await;
            let opening = if dry_run { dry } else { done };
            assert!(text.starts_with(opening), "{opening}: {text}");
            let expected = if dry_run { Vec::new() } else { vec![(extent, Side::Left)] };
            assert_eq!(sent(&backend), expected, "dry run {dry_run}");
            client.cancel().await.unwrap();
        }
    }
}

#[tokio::test]
async fn more_than_one_extent_and_a_symmetric_through_extent_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect("extents", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let none = "Give the extrusion distance as `distance` with `units`, or `through_all: true`, \
                or `through_next: true`, or `from_plane` with `to_plane`.";
    for (extra, expected) in [
        (json!({"distance": 5, "units": "mm", "through_next": true}), SEVERAL),
        (json!({"distance": 5, "units": "mm", "through_all": true}), SEVERAL),
        (json!({"through_all": true, "through_next": true}), SEVERAL),
        (json!({}), none),
        (json!({"through_all": false, "through_next": false}), none),
        (json!({"distance": 5}), "`units` is needed with `distance`"),
        (
            json!({"through_next": true, "side": "symmetric"}),
            "A through-next extrusion goes to one side only",
        ),
        (
            json!({"through_all": true, "side": "symmetric"}),
            "A through-all extrusion goes to one side only",
        ),
    ] {
        let text = err(&client, "se_extrude", extrude(extra)).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_from_to_extrusion_takes_a_base_plane_and_a_made_plane_but_not_one_twice() {
    let backend = seeded();
    let plane = MadePlane { id: PlaneId(1), document: DocId(1), base: Some(1) };
    backend.0.lock().unwrap().made_planes.push(plane);
    let client = connect("from-to", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let asked = extrude(json!({"from_plane": 1, "to_plane": "plane-1"}));
    let text = ok(&client, "se_extrude", asked).await;
    let opening = "Extruded protrusion in doc-1 through ExtrudedProtrusions.AddFromTo.\nFeature \
                   list: 0 entries before, 1 after.\nExtent: from and to (ExtentType 15 read \
                   back).\n";
    assert!(text.starts_with(opening), "{text}");
    let between = Extent::FromTo { from: PlaneParent::Base(1), to: PlaneParent::Made(PlaneId(1)) };
    assert_eq!(sent(&backend), [(between, Side::Right)]);
    let twice = extrude(json!({"from_plane": "plane-1", "to_plane": "plane-1"}));
    let text = err(&client, "se_extrude", twice).await;
    assert!(text.contains("`from_plane` and `to_plane` both name plane-1;"), "{text}");
    assert_eq!(calls(&backend), ["extrude"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_feature_deleted_again_and_a_part_without_a_body_are_error_results() {
    let deleted = "Solid Edge made the through next protrusion with no error, but it failed (its \
                   status reads failed): nothing lies ahead of the profile on its right side \
                   (try the other `side`), so it was deleted again. The sketch was not changed";
    let no_body = "a body in doc-1 for a through next extrusion to end on (it has no solid yet; \
                   the first feature of a part needs a `distance`)";
    for (error, expected) in [
        (BackendError::Failed { cause: deleted.to_owned() }, deleted),
        (BackendError::NotFound { what: no_body.to_owned() }, no_body),
    ] {
        let backend = seeded();
        backend.0.lock().unwrap().fail = Some(error);
        let client = connect("undone", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
        let text = err(&client, "se_extrude", extrude(json!({"through_next": true}))).await;
        assert!(text.contains(expected), "{expected}: {text}");
        assert_eq!(calls(&backend), ["extrude"]);
        client.cancel().await.unwrap();
    }
}
