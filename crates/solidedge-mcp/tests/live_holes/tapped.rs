// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapped form of `se_hole` end to end, against the stand-in of `live_holes.rs`: the
//! thread arrives trimmed with no diameter, a thread depth in metres, the answer gives the
//! thread as read back (and says when it is modelled), a dry run and refused arguments send
//! nothing. The standard is invented.

use std::f64::consts::PI;

use solidedge_mcp::backend::{Thread, ThreadDepth};

use super::*;

/// A tapped 1/4-20 UNC hole in doc-1 on plane 1 in millimetres at (10, 5), with `extra` on
/// top.
fn tapped(extra: Value) -> Value {
    let mut args = json!({"document": "doc-1", "plane": 1, "units": "mm", "kind": "tapped",
                          "standard": " Test Inch", "size": "1/4-20 UNC",
                          "at": [{"x": 10, "y": 5}]});
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

/// The thread the stand-in was sent.
fn sent_thread(backend: &StandIn) -> Thread {
    let specs = sent(backend);
    assert_eq!(specs.len(), 1, "{specs:?}");
    assert_eq!(specs[0].shape.diameter, 0.0);
    let HoleKind::Tapped(thread) = &specs[0].shape.kind else { panic!("{specs:?}") };
    thread.clone()
}

#[tokio::test]
async fn a_tapped_through_hole_reports_its_thread_as_read_back() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, tapped(json!({"through_all": true})), false).await;
    for expected in [
        "Placed 1 tapped hole(s) of size \"1/4-20 UNC\" from the hole database \"Test Inch\", \
         right-hand thread to the full depth of the hole, through all in doc-1 on reference \
         plane 1 (\"Top\"), into its right side.",
        "Thread read back: \"1/4-20 UNC\" from the hole database \"Test Inch\", nominal diameter \
         6.35 mm, tap drill diameter 5.1054 mm, cut at the minor diameter 4.9759 mm; thread \
         depth the full depth of the hole; right-hand.",
        "no volume is calculated to compare with",
        "1. \"Hole_1\" at (10 mm, 5 mm), status OK: x is driven by \"HoleX1\"",
        "Look at the part with se_view.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let (standard, size) = ("Test Inch".to_owned(), "1/4-20 UNC".to_owned());
    let depth = ThreadDepth::Full;
    let expected = Thread { standard, size, depth, left_handed: false, physical: false };
    assert_eq!(sent_thread(&backend), expected);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_tapped_hole_with_a_depth_is_compared_with_a_cylinder_of_its_minor_diameter() {
    let backend = seeded();
    backend.0.lock().unwrap().removes = Some(PI * (MINOR / 2.0).powi(2) * 0.01);
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = tapped(json!({"depth": 10, "thread_depth": 8, "left_handed": true}));
    let text = answer(&client, args, false).await;
    for expected in [
        "left-hand thread to 8 mm, 10 mm deep with a flat bottom in doc-1",
        "thread depth 8 mm; left-hand.",
        "Calculated: a hole of this shape removes 1.944613e-7 m^3",
        "   Volume removed: 1.944613e-7 m^3",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("only partly met material"), "{text}");
    let thread = sent_thread(&backend);
    assert_eq!((thread.depth, thread.left_handed), (ThreadDepth::Finite(0.008), true));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_tapped_dry_run_sends_nothing_and_leaves_the_size_to_the_real_call() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, tapped(json!({"depth": 10, "dry_run": true})), false).await;
    assert!(text.starts_with("Dry run: doc-1 would get 1 tapped hole(s) of size"), "{text}");
    assert!(text.contains("The size is checked when the hole is made"), "{text}");
    assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_tapped_arguments_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let long = "x".repeat(65);
    for (extra, expected) in [
        (json!({"through_all": true, "standard": null}), "A tapped hole needs `standard`"),
        (json!({"through_all": true, "size": " "}), "A tapped hole needs `size`"),
        (json!({"through_all": true, "standard": long}), "`standard` is 65 characters long"),
        (json!({"through_all": true, "diameter": 6}), "`diameter` given for a tapped hole"),
        (json!({"through_all": true, "thread_depth": 0}), "`thread_depth` is 0 mm"),
        (
            json!({"depth": 10, "thread_depth": 12}),
            "`thread_depth` is 12 mm, deeper than the hole's `depth` (10 mm)",
        ),
        (
            json!({"through_all": true, "counterbore_diameter": 10, "counterbore_depth": 3}),
            "A tapped hole cannot also be counterbored or countersunk yet",
        ),
        (json!({"through_all": true, "kind": "drilled"}), "\"tapped\" or \"tapered\""),
        (
            json!({"through_all": true, "kind": "simple", "physical_thread": true}),
            "`physical_thread` given for a simple hole, which does not take it",
        ),
    ] {
        let text = answer(&client, tapped(extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_physical_thread_arrives_asked_and_the_answer_says_it_is_modelled() {
    let backend = seeded();
    // A modelled thread removes more than the cylinder of its minor diameter.
    backend.0.lock().unwrap().removes = Some(1.3 * PI * (MINOR / 2.0).powi(2) * 0.01);
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, tapped(json!({"depth": 10, "physical_thread": true})), false).await;
    for expected in [
        "right-hand modelled thread to the full depth of the hole, 10 mm deep with a flat bottom",
        "minor diameter 4.9759 mm, the thread modelled in the solid (a physical thread)",
        "The modelled thread removes more than that, so only a removal below it is reported.",
        "Look at the part with se_view.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("only partly met material"), "{text}");
    assert!(sent_thread(&backend).physical);
    client.cancel().await.unwrap();
}
