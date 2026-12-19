// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tapered form of `se_hole` end to end, against the stand-in of `live_holes.rs`: `taper`
//! and `diameter_at` arrive as the backend's taper, the dry run and the answer name the taper
//! and the diameter the other end comes to, refused arguments send nothing, and the tool's
//! description names the kind and its arguments.

use solidedge_mcp::backend::{DiameterAt, Taper, TaperBy};

use super::*;

/// A 6 mm tapered hole 10 mm deep in doc-1 on plane 1 in millimetres at (10, 5), with `extra`
/// on top.
fn tapered(extra: Value) -> Value {
    let mut args = hole(json!({"kind": "tapered", "depth": 10}));
    args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    args
}

#[tokio::test]
async fn the_taper_arrives_with_the_end_its_diameter_is_at() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (extra, by, diameter_at) in [
        (json!({"taper": {"angle": 5}}), TaperBy::Angle(5.0), DiameterAt::Bottom),
        (
            json!({"taper": {"angle": 2.5}, "diameter_at": "bottom"}),
            TaperBy::Angle(2.5),
            DiameterAt::Bottom,
        ),
        (
            json!({"taper": {"ratio": 0.1}, "diameter_at": "top"}),
            TaperBy::Ratio(0.1),
            DiameterAt::Top,
        ),
    ] {
        let args = tapered(extra);
        answer(&client, args.clone(), false).await;
        let specs = sent(&backend);
        let shape = &specs.last().unwrap().shape;
        assert_eq!(shape.kind, HoleKind::Tapered(Taper { by, diameter_at }), "{args}");
        assert!((shape.diameter - 0.006).abs() < 1e-12, "{args}");
        let HoleExtent::Finite { depth, bottom_angle_deg: None } = shape.extent else {
            panic!("{args}: {shape:?}")
        };
        assert!((depth - 0.01).abs() < 1e-12, "{args}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_dry_run_and_the_answer_name_the_taper_and_the_other_end() {
    for (extra, shape_words, removes) in [
        (
            json!({"taper": {"angle": 5}}),
            "1 tapered hole(s) of diameter 6 mm at the bottom, tapering 5 degrees per side, \
             10 mm deep with a flat bottom (7.749773 mm at the top)",
            "Calculated: a hole of this shape removes 3.7321",
        ),
        (
            json!({"taper": {"ratio": 0.1}, "diameter_at": "top"}),
            "1 tapered hole(s) of diameter 6 mm at the top, tapering 0.1 of radius per unit of \
             depth, 10 mm deep with a flat bottom (4 mm at the bottom)",
            "Calculated: a hole of this shape removes 1.9896",
        ),
    ] {
        let backend = seeded();
        let client = connect(Mode::Full, Arc::clone(&backend)).await;
        let mut dry = tapered(extra.clone());
        dry.as_object_mut().unwrap().insert("dry_run".to_owned(), json!(true));
        let text = answer(&client, dry, false).await;
        let start = format!("Dry run: doc-1 would get {shape_words} on reference plane 1, into");
        assert!(text.starts_with(&start), "{text}");
        assert!(text.contains(removes), "{text}");
        assert!(sent(&backend).is_empty());
        // The stand-in removes a plain 6 mm cylinder 10 mm deep (282.743 mm^3): less than a
        // hole that widens upwards, more than one that narrows downwards.
        let text = answer(&client, tapered(extra.clone()), false).await;
        let start = format!("Placed {shape_words} in doc-1 on reference plane 1 (\"Top\")");
        assert!(text.starts_with(&start), "{text}");
        assert!(text.contains(removes), "{text}");
        let widens = extra.get("diameter_at").is_none();
        assert_eq!(text.contains("the hole only partly met material"), widens, "{text}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_bad_tapered_hole_is_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let angle = json!({"angle": 5});
    let one = json!({"setback": 1});
    for (args, expected) in [
        (tapered(json!({})), "A tapered hole needs `taper`"),
        (tapered(json!({"taper": {}})), "`taper` is empty"),
        (
            tapered(json!({"taper": {"angle": 5, "ratio": 0.1}})),
            "`taper` has both `angle` and `ratio`",
        ),
        (tapered(json!({"taper": {"angle": 90}})), "`taper.angle` is 90 degrees"),
        (tapered(json!({"taper": {"ratio": 0}})), "`taper.ratio` is 0;"),
        (tapered(json!({"taper": angle, "diameter_at": "middle"})), "unknown variant `middle`"),
        (
            tapered(json!({"taper": angle, "depth": null, "through_all": true})),
            "A tapered hole needs a `depth`",
        ),
        (
            tapered(json!({"taper": angle, "depth": null, "through_next": true})),
            "A tapered hole needs a `depth`",
        ),
        (
            tapered(json!({"taper": {"angle": 20}, "diameter_at": "top"})),
            "The taper closes before the hole's `depth` (10 mm)",
        ),
        (
            tapered(json!({"taper": angle, "diameter_at": "top", "bottom_angle": 118})),
            "`bottom_angle` given for a tapered hole with `diameter_at` \"top\"",
        ),
        (
            tapered(json!({"taper": angle, "bottom_angle": 118, "depth_to": "tip"})),
            "`depth_to` given for a tapered hole",
        ),
        (
            tapered(json!({"taper": angle, "start_chamfer": one})),
            "`start_chamfer` given for a tapered hole, where it was not measured",
        ),
        (
            tapered(json!({"taper": angle, "counterbore_diameter": 10})),
            "`counterbore_diameter` given for a tapered hole, which does not take it",
        ),
        (
            tapered(json!({"taper": angle, "tolerances": {"diameter": {"fit": "H7"}}})),
            "`tolerances.diameter` given for a tapered hole",
        ),
        (
            hole(json!({"through_all": true, "taper": angle})),
            "`taper` given for a simple hole, which does not take it",
        ),
        (
            hole(json!({"through_all": true, "kind": "countersink", "countersink_diameter": 12,
                        "diameter_at": "top"})),
            "`diameter_at` given for a countersink hole, which does not take it",
        ),
    ] {
        let text = answer(&client, args, true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_description_names_the_tapered_kind_and_its_arguments() {
    let client = connect(Mode::Full, seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "se_hole").unwrap();
    let description = tool.description.as_deref().unwrap();
    for named in ["\"tapered\"", "`taper`", "`diameter_at`", "a `depth` (no through hole)"] {
        assert!(description.contains(named), "{named}: {description}");
    }
    client.cancel().await.unwrap();
}
