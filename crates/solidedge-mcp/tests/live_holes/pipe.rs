// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pipe thread sizes of `se_hole` end to end, against the stand-in of `live_holes.rs`: the
//! answer names the family of a pipe size and gives its table data, a tapered pipe hole whose
//! thread is shorter than the hole is compared with no calculated volume, and the description
//! says what a pipe size gets. The standard is invented; the table data is what Solid Edge
//! 2026 read for 1/8-27 NPT and 1/8-27 NPSM.

use solidedge_mcp::backend::{PipeRead, ThreadFamily};

use super::*;

/// `ThreadLocation` of an internal thread.
const INSIDE: i64 = 4;
/// `ThreadTaperAngle` as Solid Edge reads it for every thread (radians): 2.5 degrees.
const TAPER_RAD: f64 = 0.043_633_231_3;

/// What the stand-in's hole database knows of `size`: one that ends in "NPT" is a tapered
/// pipe thread, one that ends in "NPSM" a straight pipe thread, each with its table data, and
/// any other a standard thread.
pub(crate) fn family_of(size: &str) -> (Option<ThreadFamily>, Option<PipeRead>) {
    let (location, offset) = (Some(INSIDE), Some(0.0));
    let taper_angle_rad = Some(TAPER_RAD);
    if size.ends_with("NPT") {
        let pipe = PipeRead {
            description: Some(size.to_owned()),
            external_diameter: Some(0.010_287),
            outside_length: Some(0.009_966_96),
            inside_length: Some(0.006_924_04),
            height: Some(0.000_751_84),
            location,
            offset,
            taper_angle_rad,
        };
        return (Some(ThreadFamily::TaperedPipe), Some(pipe));
    }
    if size.ends_with("NPSM") {
        let pipe = PipeRead {
            description: Some(String::new()),
            external_diameter: Some(0.008_277_86),
            outside_length: Some(0.0),
            inside_length: Some(0.0),
            height: Some(0.0),
            location,
            offset,
            taper_angle_rad,
        };
        return (Some(ThreadFamily::StraightPipe), Some(pipe));
    }
    (Some(ThreadFamily::Standard), None)
}

/// A tapped hole of `size` in doc-1 on plane 1 in millimetres at (10, 5), with `extra` on top.
fn tapped(size: &str, extra: Value) -> Value {
    let mut args = json!({"document": "doc-1", "plane": 1, "units": "mm", "kind": "tapped",
                          "standard": "Test Inch", "size": size, "at": [{"x": 10, "y": 5}]});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

#[tokio::test]
async fn a_pipe_size_reports_its_family_and_its_table_data() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (size, ending) in [
        (
            "1/8-27 NPT",
            "; right-hand; a tapered pipe thread, an internal thread: internal thread \
             description \"1/8-27 NPT\", pipe outside diameter 10.287 mm, effective thread \
             length 9.96696 mm outside and 6.92404 mm inside, thread height 0.75184 mm, thread \
             taper 2.5 degrees per side (table data: the hole is cut as a cylinder).\n",
        ),
        (
            "1/8-27 NPSM",
            "; right-hand; a straight pipe thread, an internal thread: external diameter \
             8.27786 mm (table data).\n",
        ),
        ("1/4-20 UNC", "; thread depth the full depth of the hole; right-hand.\n"),
    ] {
        let text = answer(&client, tapped(size, json!({"through_all": true})), false).await;
        let line = format!("Thread read back: \"{size}\" from the hole database \"Test Inch\"");
        assert!(text.contains(&line), "{size}: {text}");
        assert!(text.contains(ending), "{size}: {text}");
    }
    let sizes: Vec<String> = sent(&backend)
        .iter()
        .map(|spec| match &spec.shape.kind {
            HoleKind::Tapped(thread) => thread.size.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sizes, ["1/8-27 NPT", "1/8-27 NPSM", "1/4-20 UNC"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_tapered_pipe_hole_with_a_shorter_thread_has_no_calculated_volume() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let wider = "Solid Edge cuts this hole wider than the cylinder below the thread (a tapered \
                 pipe thread with a `thread_depth` shorter than the hole), so no volume is \
                 calculated to compare with.";
    for (size, extra, said) in [
        ("1/8-27 NPT", json!({"depth": 12, "thread_depth": 6}), true),
        ("1/8-27 NPT", json!({"depth": 12}), false),
        ("1/8-27 NPSM", json!({"depth": 12, "thread_depth": 6}), false),
        ("1/4-20 UNC", json!({"depth": 12, "thread_depth": 6}), false),
    ] {
        let text = answer(&client, tapped(size, extra.clone()), false).await;
        assert_eq!(text.contains(wider), said, "{size} {extra}: {text}");
        assert_eq!(text.contains("Calculated: a hole of this shape"), !said, "{size}: {text}");
    }
    // A dry run does not know the family yet: it keeps the wording of every tapped hole.
    let dry = json!({"depth": 12, "thread_depth": 6, "dry_run": true});
    let text = answer(&client, tapped("1/8-27 NPT", dry), false).await;
    assert!(text.contains("which Solid Edge gives when the hole is made, so no volume"), "{text}");
    assert!(!text.contains(wider), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_refused_modelled_tapered_pipe_thread_is_an_error_result() {
    let backend = seeded();
    let cause = "Solid Edge does not model a tapered pipe thread, and the size \"1/8-27 NPT\" of \
                 the standard \"Test Inch\" is one";
    backend.0.lock().unwrap().failure = Some(cause.to_owned());
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let asked = tapped("1/8-27 NPT", json!({"through_all": true, "physical_thread": true}));
    let text = answer(&client, asked, true).await;
    assert!(text.contains(cause), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_description_says_what_a_pipe_size_gets() {
    let client = connect(Mode::Full, seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "se_hole").unwrap();
    let description = tool.description.as_deref().unwrap();
    for named in ["\"1/8-27 NPT\"", "a tapered pipe thread cannot be modelled"] {
        assert!(description.contains(named), "{named}: {description}");
    }
    client.cancel().await.unwrap();
}
