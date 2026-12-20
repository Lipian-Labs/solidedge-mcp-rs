// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plane tool (`se_plane`) and `se_sketch` on a made plane end to end, against the
//! stand-in of `live_modeling.rs`: the tool's listing, a dry run and refused arguments send
//! nothing, the offset arrives in metres with its sign, the answer names the id, the name,
//! the parent and the next step, a plane on a plane keeps the base it is parallel to, a plane
//! that reads back wrong is an error result, and a sketch takes a plane id or a number.
//! Every name is invented; expected text is written by hand.

use solidedge_mcp::backend::modeling::plane::{PLANE_ADDED, PLANE_MAY_BE_ADDED, PlanePlacement};
use solidedge_mcp::backend::{PlaneId, PlaneParent};

use super::*;

/// `se_plane`'s arguments for a plane 50 mm to the right of base plane 1 of doc-1, with
/// `extra` on top.
fn plane(extra: Value) -> Value {
    let mut args = json!({"document": "doc-1", "from": 1, "offset": 50, "units": "mm"});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

/// `se_sketch`'s arguments for the rectangle on `plane` of doc-1.
fn sketch_on(plane: Value) -> Value {
    json!({"document": "doc-1", "plane": plane, "units": "mm", "elements": rectangle()})
}

#[tokio::test]
async fn the_plane_tool_says_what_it_takes_and_the_sketch_tool_takes_a_number_or_an_id() {
    let client = connect("plane-list", Mode::Full, seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "se_plane").unwrap();
    let description = tool.description.as_deref().unwrap();
    for phrase in ["is not zero", "deleted again", "a plane cannot be deleted"] {
        assert!(description.contains(phrase), "{phrase}: {description}");
    }
    let schema = Value::Object((*tool.input_schema).clone());
    let mut required: Vec<&str> =
        schema["required"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    required.sort_unstable();
    // `offset` with `units`, or `angle` with `pivot`: the tool checks which.
    assert_eq!(required, ["document", "from"]);
    let sketch = tools.iter().find(|t| t.name == "se_sketch").unwrap();
    let description = sketch.description.as_deref().unwrap();
    assert!(description.contains("the id of a plane se_plane made"), "{description}");
    // A number stays a valid `plane`: its schema offers an integer and a string.
    let schema = Value::Object((*sketch.input_schema).clone());
    let field = &schema["properties"]["plane"];
    let shape = match field["$ref"].as_str() {
        Some(path) => schema.pointer(path.trim_start_matches('#')).unwrap(),
        None => field,
    };
    let shape = shape.to_string();
    assert!(shape.contains("\"integer\"") && shape.contains("\"string\""), "{shape}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_dry_run_and_refused_arguments_send_nothing() {
    let backend = seeded();
    let server = Arc::clone(&backend) as Arc<dyn Backend>;
    let client = connect("plane-dry", Mode::Full, server).await;
    let named = plane(json!({"name": "Top of post", "dry_run": true}));
    let dry = ok(&client, "se_plane", named).await;
    assert_eq!(
        dry,
        "Dry run: a reference plane would be added to doc-1, 50 mm to the right of reference \
         plane 1, named \"Top of post\".\nNothing was sent to Solid Edge and nothing changed.\n"
    );
    for (extra, expected) in [
        (json!({"offset": 0}), "`offset` is 0 mm; give a distance that is not zero"),
        (json!({"offset": 1e9}), "at most 100 m"),
        (json!({"document": "doc-9"}), "No document doc-9 was created in this session"),
        (json!({"from": 4}), "`from` is 4; give 1, 2 or 3 (a base reference plane)"),
        (json!({"from": "plane-1"}), "No plane plane-1 was made in this session (known: none)."),
        (json!({"from": "top"}), "`from` is \"top\"; give 1, 2 or 3"),
        (json!({"name": " "}), "`name` must be 1 to 64 characters"),
        (json!({"units": "cm"}), "unknown variant `cm`"),
    ] {
        let text = err(&client, "se_plane", plane(extra)).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let unknown = err(&client, "se_sketch", sketch_on(json!("plane-1"))).await;
    assert!(unknown.contains("No plane plane-1 was made in this session"), "{unknown}");
    let malformed = err(&client, "se_sketch", sketch_on(json!("Top"))).await;
    assert!(malformed.contains("`plane` is \"Top\"; give 1, 2 or 3"), "{malformed}");
    let range = err(&client, "se_sketch", sketch_on(json!(4))).await;
    assert!(range.contains("`plane` is 4; give 1, 2 or 3"), "{range}");
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_offset_arrives_in_metres_with_its_sign_and_the_answer_names_the_plane() {
    let cases = [
        (json!({"offset": 50, "units": "mm"}), 0.05, 2, "50 mm to the right of"),
        (json!({"offset": -50, "units": "mm"}), -0.05, 1, "50 mm to the left of"),
        (json!({"offset": 2, "units": "in", "from": 3}), 0.0508, 2, "2 in to the right of"),
    ];
    for (extra, metres, side, words) in cases {
        let backend = seeded();
        let server = Arc::clone(&backend) as Arc<dyn Backend>;
        let client = connect("plane-units", Mode::Full, server).await;
        let text = ok(&client, "se_plane", plane(extra)).await;
        let start = "Plane plane-1, named \"RefPlane_4\", added to doc-1: ";
        assert!(text.starts_with(start), "{text}");
        assert!(text.contains(words), "{words}: {text}");
        let read = "status OK, global. Reference planes: 3 before, 4 after.";
        assert!(text.contains(read), "{text}");
        assert!(text.ends_with("Next: se_sketch with plane \"plane-1\".\n"), "{text}");
        {
            let s = backend.0.lock().unwrap();
            assert_eq!(s.calls, ["plane"]);
            let sent = &s.planes[0];
            let PlanePlacement::Offset { metres: offset, .. } = sent.place else {
                panic!("{sent:?}")
            };
            assert!((offset - metres).abs() < 1e-12, "{offset}");
            assert!((sent.amount() - metres.abs()).abs() < 1e-12, "{}", sent.amount());
            assert_eq!((sent.side(), sent.name.as_deref()), (side, None));
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_named_plane_a_plane_on_it_and_a_sketch_on_that_keep_the_base_plane() {
    let backend = seeded();
    let server = Arc::clone(&backend) as Arc<dyn Backend>;
    let client = connect("plane-chain", Mode::Full, server).await;
    let top = ok(&client, "se_plane", plane(json!({"from": 3, "name": " Top of post "}))).await;
    assert_eq!(
        top,
        "Plane plane-1, named \"Top of post\", added to doc-1: 50 mm to the right of reference \
         plane 3.\n\
         Read back: made as \"RefPlane_4\", status OK, global. Reference planes: 3 before, 4 \
         after.\n\
         Next: se_sketch with plane \"plane-1\".\n"
    );
    let above = ok(&client, "se_plane", plane(json!({"from": "plane-1", "offset": -5}))).await;
    assert!(
        above.starts_with(
            "Plane plane-2, named \"RefPlane_5\", added to doc-1: 5 mm to the left of plane-1 \
             (parallel to reference plane 3).\n"
        ),
        "{above}"
    );
    let dry = ok(&client, "se_sketch", {
        let mut args = sketch_on(json!("plane-2"));
        args["dry_run"] = json!(true);
        args
    })
    .await;
    let start = "Dry run: doc-1 on plane-2 (parallel to reference plane 3) would get 4 line(s)";
    assert!(dry.starts_with(start), "{dry}");
    let sketch = ok(&client, "se_sketch", sketch_on(json!("plane-2"))).await;
    assert!(
        sketch.starts_with("Sketch sketch-3 on plane-2 (parallel to reference plane 3) ("),
        "{sketch}"
    );
    let number = ok(&client, "se_sketch", sketch_on(json!(2))).await;
    assert!(number.starts_with("Sketch sketch-4 on reference plane 2 ("), "{number}");
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["plane", "plane", "sketch", "sketch"]);
        assert_eq!(s.planes[0].name.as_deref(), Some("Top of post"));
        assert_eq!((s.planes[0].from, s.planes[0].base), (PlaneParent::Base(3), Some(3)));
        let second = (s.planes[1].from, s.planes[1].base);
        assert_eq!(second, (PlaneParent::Made(PlaneId(1)), Some(3)));
        assert_eq!((s.sketches[0].plane, s.sketches[0].on), (Some(3), Some(PlaneId(2))));
        assert_eq!((s.sketches[1].plane, s.sketches[1].on), (Some(2), None));
    }
    // A plane of doc-1 is not a plane of doc-2.
    let mut other = sketch_on(json!("plane-1"));
    other["document"] = json!("doc-2");
    let text = err(&client, "se_sketch", other).await;
    assert!(text.contains("Plane plane-1 belongs to doc-1, not doc-2."), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_plane_that_reads_back_wrong_is_an_error_result_and_gets_no_id() {
    for (reads, expected) in [
        ((Some(PLANE_STATUS_OK), Some(false)), "status OK, not global (a hidden local plane)"),
        ((Some(1_216_476_311), Some(true)), "status failed, global"),
        ((None, Some(true)), "status unknown, global"),
    ] {
        let backend = seeded();
        backend.0.lock().unwrap().plane_reads = Some(reads);
        let server = Arc::clone(&backend) as Arc<dyn Backend>;
        let client = connect("plane-bad", Mode::Full, server).await;
        let text = err(&client, "se_plane", plane(json!({}))).await;
        assert!(text.contains("did not read back as a real reference plane"), "{text}");
        assert!(text.contains(expected), "{expected}: {text}");
        assert!(text.contains("It was not registered and was deleted again."), "{text}");
        let later = err(&client, "se_sketch", sketch_on(json!("plane-1"))).await;
        assert!(later.contains("No plane plane-1 was made in this session"), "{later}");
        assert_eq!(calls(&backend), ["plane"]);
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn an_error_once_the_plane_may_be_there_says_so_in_the_tools_answer() {
    let waited = Duration::from_millis(250);
    let late = format!("RefPlanes.AddParallelByDistance ({PLANE_MAY_BE_ADDED})");
    let after = format!("RefPlane.Status ({PLANE_ADDED})");
    let cases = [
        (BackendError::Timeout { what: late, waited }, PLANE_MAY_BE_ADDED),
        (BackendError::Timeout { what: after, waited }, PLANE_ADDED),
    ];
    for (error, note) in cases {
        let backend = seeded();
        backend.0.lock().unwrap().fail = Some(error);
        let server = Arc::clone(&backend) as Arc<dyn Backend>;
        let client = connect("plane-added", Mode::Full, server).await;
        let text = err(&client, "se_plane", plane(json!({}))).await;
        assert!(text.contains("Solid Edge did not answer"), "{text}");
        assert!(text.contains(note), "{text}");
        assert!(text.contains("look at the document before calling again"), "{text}");
        assert_eq!(calls(&backend), ["plane"]);
        client.cancel().await.unwrap();
    }
}
