// SPDX-License-Identifier: MIT OR Apache-2.0
//! A counterdrill and the options of `se_hole` end to end, against the stand-in of
//! `live_holes.rs`: the chamfers, what the depth is measured to, the cut diameter and the
//! thread clearance arrive in metres and degrees, the answer names them, refused arguments
//! send nothing, and the tool's description names every one. The standard is invented.

use solidedge_mcp::backend::{Chamfer, CutDiameter, DepthTo, HoleOptions, Units};

use super::*;

/// A tapped 1/4-20 UNC hole in doc-1 on plane 1 in millimetres at (10, 5), with `extra` on
/// top.
pub(super) fn tapped(extra: Value) -> Value {
    let mut args = hole(json!({"kind": "tapped", "diameter": null, "standard": "Test Inch",
                               "size": "1/4-20 UNC"}));
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

/// A 6 mm counterbored hole 10 mm deep, 10 mm wide for 3 mm, with `extra` on top.
pub(super) fn counterbored(extra: Value) -> Value {
    let mut args = hole(json!({"depth": 10, "kind": "counterbore", "counterbore_diameter": 10,
                               "counterbore_depth": 3}));
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

#[tokio::test]
async fn the_options_arrive_in_metres_and_degrees() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let none = HoleOptions::default();
    let chamfer = |setback: f64, angle_deg: f64| Some(Chamfer { setback, angle_deg });
    let clearance = 0.1 * Units::Millimetre.metres();
    for (args, expected) in [
        (
            hole(json!({"through_all": true, "start_chamfer": {"setback": 1},
                        "end_chamfer": {"setback": 0.5, "angle": 30}})),
            HoleOptions {
                start_chamfer: chamfer(0.001, 45.0),
                end_chamfer: chamfer(0.0005, 30.0),
                ..none
            },
        ),
        (
            counterbored(json!({"neck_chamfer": {"setback": 0.5, "angle": 60}})),
            HoleOptions { neck_chamfer: chamfer(0.0005, 60.0), ..none },
        ),
        (
            hole(json!({"depth": 10, "bottom_angle": 118, "depth_to": "tip"})),
            HoleOptions { depth_to: Some(DepthTo::Tip), ..none },
        ),
        (
            tapped(json!({"through_all": true, "cut_diameter": "tap_drill"})),
            HoleOptions { cut_diameter: Some(CutDiameter::TapDrill), ..none },
        ),
        (
            tapped(json!({"through_all": true, "physical_thread": true,
                          "thread_clearance": 0.1})),
            HoleOptions { thread_clearance: Some(clearance), ..none },
        ),
        (hole(json!({"through_all": true})), none),
    ] {
        answer(&client, args.clone(), false).await;
        let specs = sent(&backend);
        assert_eq!(specs.last().map(|spec| spec.options), Some(expected), "{args}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_counterdrill_arrives_with_its_sizes_and_is_named_in_the_answer() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = hole(json!({"depth": 15, "kind": "counterdrill", "counterbore_diameter": 11,
                           "counterbore_depth": 3}));
    let text = answer(&client, args, false).await;
    for expected in [
        "Placed 1 counterdrill hole(s) of diameter 6 mm, counterdrill 11 mm wide and 3 mm deep \
         with a cone of 118 degrees, 15 mm deep with a flat bottom in doc-1",
        "Calculated: a hole of this shape removes 6.696167e-7 m^3",
        // The stand-in removes a plain cylinder 10 mm deep: less than the counterdrill.
        "the hole only partly met material",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let specs = sent(&backend);
    let HoleKind::Counterdrill { diameter, depth, angle_deg } = specs[0].shape.kind else {
        panic!("{specs:?}")
    };
    assert!((diameter - 0.011).abs() < 1e-12 && (depth - 0.003).abs() < 1e-12, "{specs:?}");
    assert_eq!(angle_deg, 118.0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_answer_names_the_options_and_what_they_mean_for_the_volume() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (args, said) in [
        (
            hole(json!({"depth": 10, "start_chamfer": {"setback": 1}})),
            vec![
                "10 mm deep with a flat bottom, start chamfer 1 mm at 45 degrees in doc-1",
                "from solid material. A chamfer removes more than that, so only a removal below \
                 it is reported.",
            ],
        ),
        (
            hole(json!({"depth": 10, "bottom_angle": 118, "depth_to": "tip"})),
            vec![
                "10 mm deep to a V bottom of 118 degrees, the depth measured to the tip of the V \
                 bottom in doc-1",
                "Calculated: a hole of this shape removes 2.487655e-7 m^3",
            ],
        ),
        (
            tapped(json!({"depth": 10, "cut_diameter": "tap_drill"})),
            vec![
                "10 mm deep with a flat bottom, cut at the tap drill diameter in doc-1",
                "minor diameter 4.9759 mm, cut at the tap drill diameter 5.1054 mm; thread depth",
                "Calculated: a hole of this shape removes 2.047149e-7 m^3",
            ],
        ),
        (
            tapped(json!({"depth": 10, "physical_thread": true, "thread_clearance": 0.1})),
            vec![
                "10 mm deep with a flat bottom, thread clearance 0.1 mm in doc-1",
                "the thread modelled in the solid (a physical thread) with a clearance of 0.1 mm;",
            ],
        ),
    ] {
        let text = answer(&client, args.clone(), false).await;
        for expected in said {
            assert!(text.contains(expected), "{args} {expected}: {text}");
        }
        assert!(!text.contains("only partly met material"), "{args}: {text}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_options_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let one = json!({"setback": 1});
    for (args, expected) in [
        (
            hole(json!({"depth": 10, "kind": "counterdrill", "counterbore_diameter": 11})),
            "A counterdrill needs `counterbore_diameter` and `counterbore_depth`",
        ),
        (
            hole(json!({"through_all": true, "kind": "countersink", "countersink_diameter": 12,
                        "start_chamfer": one})),
            "`start_chamfer` given for a countersink hole",
        ),
        (
            hole(json!({"depth": 10, "end_chamfer": one})),
            "`end_chamfer` is for a hole that goes through the part",
        ),
        (
            hole(json!({"through_all": true, "neck_chamfer": one})),
            "`neck_chamfer` is for a counterbore hole",
        ),
        (
            hole(json!({"through_all": true, "start_chamfer": {"setback": 0}})),
            "`start_chamfer.setback` is 0 mm",
        ),
        (
            hole(json!({"through_all": true, "start_chamfer": {"setback": 1, "angle": 90}})),
            "`start_chamfer.angle` is 90 degrees",
        ),
        (hole(json!({"through_all": true, "start_chamfer": {}})), "missing field `setback`"),
        (
            hole(json!({"depth": 10, "depth_to": "tip"})),
            "`depth_to` is for a hole with a `depth` and a `bottom_angle`",
        ),
        (
            hole(json!({"depth": 10, "bottom_angle": 118, "depth_to": "point"})),
            "unknown variant `point`",
        ),
        (
            hole(json!({"through_all": true, "cut_diameter": "minor"})),
            "`cut_diameter` is for a tapped hole",
        ),
        (
            tapped(json!({"through_all": true, "cut_diameter": "nominal",
                          "physical_thread": true})),
            "`cut_diameter` cannot be given with `physical_thread: true`",
        ),
        (
            tapped(json!({"through_all": true, "thread_clearance": 0.1})),
            "`thread_clearance` is for a modelled thread",
        ),
    ] {
        let text = answer(&client, args, true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_description_names_the_counterdrill_and_every_option() {
    let client = connect(Mode::Full, seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "se_hole").unwrap();
    let description = tool.description.as_deref().unwrap();
    for named in [
        "\"counterdrill\"",
        "`start_chamfer`",
        "`end_chamfer`",
        "`neck_chamfer`",
        "`depth_to: \"tip\"`",
        "`cut_diameter`",
        "`thread_clearance`",
        "A chamfer adds to the calculated volume",
    ] {
        assert!(description.contains(named), "{named}: {description}");
    }
    client.cancel().await.unwrap();
}
