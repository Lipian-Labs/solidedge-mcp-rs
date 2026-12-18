// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `tolerances` argument of `se_hole` end to end, against the stand-in of `live_holes.rs`:
//! the deviations arrive in metres and the fit classes as given, the answer names each
//! tolerance and a fit's limits as read back, a dry run says they are read later, refused
//! arguments send nothing, and the tool's description names the argument.

use solidedge_mcp::backend::{ClassName, Deviations, Fit, Tolerance, Tolerances, Units};

use super::options::{counterbored, tapped};
use super::*;

/// What every tolerance line ends with.
const STORED: &str = "A tolerance is stored on the hole and does not change the solid.";

/// `upper` and `lower` millimetres as deviations in metres.
fn deviations(upper: f64, lower: f64) -> Deviations {
    let metres = Units::Millimetre.metres();
    Deviations { upper: upper * metres, lower: lower * metres }
}

/// The fit class `name`.
fn class(name: &str) -> ClassName {
    ClassName::parse(name, "fit").unwrap()
}

#[tokio::test]
async fn the_tolerances_arrive_in_metres_with_their_fit_classes() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let none = Tolerances::default();
    let fit = Fit { hole: class("H7"), shaft: Some(class("g6")) };
    for (args, expected) in [
        (
            hole(json!({"through_all": true,
                        "tolerances": {"diameter": {"upper": 0.1, "lower": -0.05}}})),
            Tolerances { diameter: Some(Tolerance::Unit(deviations(0.1, -0.05))), ..none },
        ),
        (
            hole(json!({"depth": 10, "tolerances": {"diameter": {"fit": "H7", "shaft": "g6"},
                                                    "depth": {"upper": 0.2, "lower": 0}}})),
            Tolerances {
                diameter: Some(Tolerance::Fit(fit)),
                depth: Some(deviations(0.2, 0.0)),
                ..none
            },
        ),
        (
            counterbored(json!({"tolerances": {
                "counterbore_diameter": {"upper": 0.1, "lower": 0},
                "counterbore_depth": {"upper": 0, "lower": -0.1}}})),
            Tolerances {
                counterbore_diameter: Some(deviations(0.1, 0.0)),
                counterbore_depth: Some(deviations(0.0, -0.1)),
                ..none
            },
        ),
        (
            hole(json!({"through_all": true, "kind": "countersink", "countersink_diameter": 12,
                        "tolerances": {"countersink_diameter": {"upper": 0.3, "lower": -0.3}}})),
            Tolerances { countersink_diameter: Some(deviations(0.3, -0.3)), ..none },
        ),
        (
            tapped(json!({"depth": 10, "tolerances": {"depth": {"upper": 0.2, "lower": -0.2}}})),
            Tolerances { depth: Some(deviations(0.2, -0.2)), ..none },
        ),
        (hole(json!({"through_all": true})), none),
    ] {
        answer(&client, args.clone(), false).await;
        let specs = sent(&backend);
        assert_eq!(specs.last().map(|spec| spec.options.tolerances), Some(expected), "{args}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_answer_names_each_tolerance_and_a_fits_limits_as_read_back() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (args, said) in [
        (
            hole(json!({"depth": 10,
                        "tolerances": {"diameter": {"upper": 0.1, "lower": -0.05}}})),
            "Tolerances: diameter +0.1 / -0.05 mm. A tolerance is stored on the hole and does \
             not change the solid.",
        ),
        (
            // The stand-in reads back the limits of H7 on 6 mm for any fit class.
            hole(json!({"depth": 10, "tolerances": {"diameter": {"fit": "H7"}}})),
            "Tolerances: diameter H7 (+0.0127 / 0 mm, read back). A tolerance is stored",
        ),
        (
            hole(json!({"depth": 10, "tolerances": {"diameter": {"fit": "H7", "shaft": "g6"},
                                                    "depth": {"upper": 0.2, "lower": 0}}})),
            "Tolerances: diameter H7 with shaft g6 (+0.0127 / 0 mm, read back); depth +0.2 / 0 \
             mm. A tolerance is stored",
        ),
    ] {
        let text = answer(&client, args.clone(), false).await;
        assert!(text.contains(said), "{args} {said}: {text}");
        // The stand-in removes the plain hole: a tolerance changes nothing in the volume.
        assert!(text.contains("Calculated: a hole of this shape removes 2.827433e-7 m^3"));
        assert!(!text.contains("only partly met material"), "{args}: {text}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_dry_run_names_the_fit_and_says_its_limits_are_read_later() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = hole(json!({"depth": 10, "dry_run": true,
                           "tolerances": {"diameter": {"fit": "H7"},
                                          "depth": {"upper": 0.2, "lower": -0.1}}}));
    let text = answer(&client, args, false).await;
    for expected in [
        "Tolerances: diameter H7 (its limits are read when the hole is made); depth +0.2 / -0.1 \
         mm.",
        STORED,
        "Nothing was sent to Solid Edge",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_tolerances_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let usual = json!({"upper": 0.1, "lower": -0.05});
    for (args, expected) in [
        (hole(json!({"through_all": true, "tolerances": {}})), "`tolerances` is empty"),
        (
            hole(json!({"through_all": true, "tolerances": {"diameter": {}}})),
            "`tolerances.diameter` is empty; give `upper` and `lower`",
        ),
        (
            hole(json!({"through_all": true,
                        "tolerances": {"diameter": {"upper": 0.1, "fit": "H7"}}})),
            "`tolerances.diameter` has `upper` or `lower` together with `fit` or `shaft`",
        ),
        (
            hole(json!({"through_all": true, "tolerances": {"diameter": {"upper": 0.1}}})),
            "`tolerances.diameter` needs both `upper` and `lower`",
        ),
        (
            hole(json!({"depth": 10, "tolerances": {"depth": {"fit": "H7"}}})),
            "`tolerances.depth` has a `fit` or `shaft`; a fit class is for the hole's diameter",
        ),
        (
            hole(json!({"through_all": true, "tolerances": {"diameter": {"fit": "H7/g6"}}})),
            "a fit class holds only letters and digits",
        ),
        (
            hole(json!({"through_all": true, "tolerances": {"depth": usual}})),
            "`tolerances.depth` is for a hole with a `depth`",
        ),
        (
            hole(json!({"through_all": true, "tolerances": {"counterbore_depth": usual}})),
            "`tolerances.counterbore_depth` given for a simple hole",
        ),
        (
            tapped(json!({"through_all": true, "tolerances": {"diameter": usual}})),
            "`tolerances.diameter` given for a tapped hole",
        ),
        (
            hole(json!({"through_all": true,
                        "tolerances": {"diameter": {"upper": -0.1, "lower": 0.1}}})),
            "`tolerances.diameter.upper` is -0.1, below `lower` (+0.1)",
        ),
        (
            hole(json!({"through_all": true,
                        "tolerances": {"diameter": {"upper": 0, "lower": 0}}})),
            "`tolerances.diameter` has `upper` and `lower` both 0",
        ),
        (
            hole(json!({"through_all": true,
                        "tolerances": {"diameter": {"upper": 7, "lower": 0}}})),
            "`tolerances.diameter.upper` is +7 mm, not smaller than the diameter it belongs to",
        ),
    ] {
        let text = answer(&client, args, true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_description_names_the_tolerances() {
    let client = connect(Mode::Full, seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "se_hole").unwrap();
    let description = tool.description.as_deref().unwrap();
    for named in ["`tolerances`", "{\"fit\": \"H7\"}", "does not change the solid"] {
        assert!(description.contains(named), "{named}: {description}");
    }
    client.cancel().await.unwrap();
}
