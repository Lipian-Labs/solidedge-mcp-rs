// SPDX-License-Identifier: MIT OR Apache-2.0
//! Angled planes (`se_plane` with `angle` and `pivot`) end to end, against the stand-in of
//! `live_modeling.rs`: the angle and the pivot arrive as given, the answer names them and the
//! normal read back, refused arguments send nothing, and a plane parallel to an angled plane
//! and a sketch on one have no base plane: the sketch plans the base axes as any other, is
//! located against construction lines and says where its axes lie. Every name is invented;
//! expected text is written by hand.

use solidedge_mcp::backend::{PlaneId, PlaneParent, PlanePlacement};

use super::*;

/// `se_plane`'s arguments for a plane 30 degrees from base plane 1 of doc-1 about its line
/// with base plane 2, with `extra` on top.
fn angled(extra: Value) -> Value {
    let mut args = json!({"document": "doc-1", "from": 1, "angle": 30, "pivot": 2});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

/// `se_sketch`'s arguments for the rectangle on `plane` of doc-1.
fn sketch_on(plane: Value) -> Value {
    json!({"document": "doc-1", "plane": plane, "units": "mm", "elements": rectangle()})
}

#[tokio::test]
async fn the_angle_and_the_pivot_arrive_as_given_and_the_answer_shows_the_normal() {
    let backend = seeded();
    let server = Arc::clone(&backend) as Arc<dyn Backend>;
    let client = connect("plane-angled", Mode::Full, server).await;
    let text = ok(&client, "se_plane", angled(json!({}))).await;
    assert_eq!(
        text,
        "Plane plane-1, named \"RefPlane_4\", added to doc-1: 30 degrees from reference plane 1 \
         about its line with reference plane 2.\n\
         Read back: made as \"RefPlane_4\", status OK, global. Reference planes: 3 before, 4 \
         after.\n\
         Normal: 0.5, 0, 0.866.\n\
         Next: se_sketch with plane \"plane-1\".\n"
    );
    let below = ok(&client, "se_plane", angled(json!({"angle": -20, "pivot": 3}))).await;
    let words = "-20 degrees from reference plane 1 about its line with reference plane 3";
    assert!(below.contains(words), "{below}");
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["plane", "plane"]);
        let place = PlanePlacement::Angle { degrees: 30.0, pivot: PlaneParent::Base(2) };
        let first = (s.planes[0].from, s.planes[0].base, s.planes[0].place);
        assert_eq!(first, (PlaneParent::Base(1), None, place));
        assert!((s.planes[0].amount() - 30.0_f64.to_radians()).abs() < 1e-12);
        assert_eq!((s.planes[0].side(), s.planes[1].side()), (2, 1));
        assert_eq!(s.made_planes[0].base, None, "parallel to no base plane");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn refused_angles_pivots_and_mixed_arguments_send_nothing() {
    let backend = seeded();
    let server = Arc::clone(&backend) as Arc<dyn Backend>;
    let client = connect("plane-angled-bad", Mode::Full, server).await;
    for (extra, expected) in [
        (json!({"offset": 5, "units": "mm"}), "`offset` cannot go with `angle` or `pivot`"),
        (json!({"units": "mm"}), "`units` goes with `offset` only"),
        (json!({"pivot": null}), "`angle` needs `pivot`"),
        (json!({"angle": 0}), "at 0 or 180 degrees the plane would lie on `from`"),
        (json!({"angle": 180}), "at 0 or 180 degrees the plane would lie on `from`"),
        (json!({"angle": 360}), "more than -360 and less than 360"),
        (json!({"pivot": 1}), "`pivot` is reference plane 1, the same plane as `from`"),
        (json!({"pivot": 4}), "`pivot` is 4; give 1, 2 or 3"),
        (json!({"pivot": "plane-9"}), "No plane plane-9 was made in this session"),
    ] {
        let text = err(&client, "se_plane", angled(extra)).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let pivot_alone = json!({"document": "doc-1", "from": 1, "pivot": 2});
    let text = err(&client, "se_plane", pivot_alone).await;
    assert!(text.contains("`pivot` goes with `angle` only"), "{text}");
    let nothing = json!({"document": "doc-1", "from": 1});
    let text = err(&client, "se_plane", nothing).await;
    assert!(text.contains("Neither `offset` nor `angle` was given"), "{text}");
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_sketch_on_a_plane_parallel_to_an_angled_plane_is_located_and_gives_its_axes() {
    let backend = seeded();
    let server = Arc::clone(&backend) as Arc<dyn Backend>;
    let client = connect("plane-angled-chain", Mode::Full, server).await;
    ok(&client, "se_plane", angled(json!({}))).await;
    let parallel = json!({"document": "doc-1", "from": "plane-1", "offset": 5, "units": "mm"});
    let text = ok(&client, "se_plane", parallel).await;
    assert!(text.contains(": 5 mm to the right of plane-1 (an angled plane).\n"), "{text}");
    assert!(!text.contains("Normal"), "{text}");
    let dry = ok(&client, "se_sketch", {
        let mut args = sketch_on(json!("plane-1"));
        args["dry_run"] = json!(true);
        args
    })
    .await;
    let start = "Dry run: doc-1 on plane-1 (an angled plane) would get 4 line(s)";
    assert!(dry.starts_with(start), "{dry}");
    assert!(dry.contains("\n- point on: element 1 start on the base y axis\n"), "{dry}");
    assert!(!dry.contains("not added"), "{dry}");
    let sketch = ok(&client, "se_sketch", sketch_on(json!("plane-2"))).await;
    assert!(sketch.starts_with("Sketch sketch-3 on plane-2 (an angled plane) ("), "{sketch}");
    let located = "\nThe sketch is located against two fixed construction lines through its \
                   origin, along its x and y axes.\n\
                   Sketch axes in the part: origin (0, 0, 0) mm; x along (0, -1, 0); y along \
                   (0.866, 0, -0.5).\n\
                   Next: se_extrude or se_revolve with sketch \"sketch-3\".\n";
    assert!(sketch.ends_with(located), "{sketch}");
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["plane", "plane", "sketch"]);
        assert_eq!((s.planes[1].from, s.planes[1].base), (PlaneParent::Made(PlaneId(1)), None));
        assert_eq!((s.sketches[0].plane, s.sketches[0].on), (None, Some(PlaneId(2))));
    }
    client.cancel().await.unwrap();
}
