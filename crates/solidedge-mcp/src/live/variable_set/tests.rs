// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variable_set`'s arguments and text, and the dimension-name lines of `se_sketch`, without
//! Solid Edge. Every name is invented; expected text is written by hand.

use super::*;
use crate::backend::formula::FormulaRefusal;
use crate::backend::modeling::{DocId, VolumeAccuracy};
use crate::backend::variable_set::Scan;

fn reg() -> Registered {
    Registered { documents: vec![DocId(1)], ..Registered::default() }
}

fn args(
    formula: Option<&str>,
    value: Option<f64>,
    units: Option<ValueUnitsArg>,
) -> VariableSetArgs {
    VariableSetArgs {
        document: "doc-1".to_owned(),
        name: "Width".to_owned(),
        formula: formula.map(str::to_owned),
        value,
        units,
        expose: None,
        expose_name: None,
        comment: None,
        min: None,
        max: None,
        min_exclusive: None,
        max_exclusive: None,
        allowed: None,
        clear_limit: None,
        dry_run: None,
    }
}

fn spec(change: Change) -> VariableSetSpec {
    VariableSetSpec::new(DocId(1), "Width", change).unwrap()
}

fn done(action: SetAction, outcome: Result<SetResult, VariableRefusal>) -> VariableSetDone {
    let scan = Scan { read: 2, total: Some(2), dimensions: true };
    VariableSetDone { name: "Width".to_owned(), action, scan, outcome }
}

fn entry(name: &str, value: f64, formula: &str) -> EntryState {
    EntryState {
        name: name.to_owned(),
        value: Some(value),
        formula: Some(formula.to_owned()),
        units: Some(UNITS_DISTANCE),
    }
}

#[test]
fn exactly_one_of_formula_or_value_is_taken() {
    let formula = prepare_variable_set(&args(Some("Height/2"), None, None), &reg()).unwrap();
    assert_eq!(formula.change, Change::Formula("Height/2".to_owned()));
    let value = prepare_variable_set(&args(None, Some(3.0), Some(ValueUnitsArg::In)), &reg());
    assert_eq!(value.unwrap().change, Change::Value { value: 3.0, units: ValueUnits::Inch });
    let none = prepare_variable_set(&args(None, Some(2.0), Some(ValueUnitsArg::Scalar)), &reg());
    assert_eq!(none.unwrap().change.text(), "2");
    let angle = prepare_variable_set(&args(Some("Bend/2"), None, Some(ValueUnitsArg::Deg)), &reg());
    assert_eq!(angle.unwrap().units, Some(ValueUnits::Degree));
    let cases = [
        (args(Some("1"), Some(1.0), Some(ValueUnitsArg::Mm)), "not both"),
        (args(None, Some(1.0), None), "`value` needs `units`"),
        (args(None, None, None), "Give `formula`"),
    ];
    for (a, expected) in cases {
        let err = prepare_variable_set(&a, &reg()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
    let mut other = args(Some("1"), None, None);
    other.document = "doc-7".to_owned();
    assert!(prepare_variable_set(&other, &reg()).unwrap_err().contains("No document doc-7"));
}

#[test]
fn units_arrive_by_their_names() {
    let json = r#"["in", "mm", "deg", "none"]"#;
    let parsed: Vec<ValueUnitsArg> = serde_json::from_str(json).unwrap();
    let labels: Vec<&str> = parsed.into_iter().map(|u| u.units().label()).collect();
    assert_eq!(labels, ["in", "mm", "deg", ""]);
    assert_eq!(ValueUnitsArg::Scalar.units(), ValueUnits::Scalar);
}

#[test]
fn dimension_names_count_elements_from_one() {
    let arg = |element| DimensionNameArg {
        element,
        kind: NameKindArg::Diameter,
        name: " TubeOD ".to_owned(),
        formula: Some("Width".to_owned()),
    };
    let names = dimension_names(Some(&[arg(1)])).unwrap();
    assert_eq!((names[0].element, names[0].kind), (0, NameKind::Diameter));
    assert_eq!(names[0].name, "TubeOD");
    assert!(dimension_names(Some(&[arg(0)])).unwrap_err().contains("counts from 1"));
    assert!(dimension_names(None).unwrap().is_empty());
}

#[test]
fn an_edit_lists_the_new_values_what_follows_and_the_volumes() {
    let result = SetResult {
        entry: Some(entry("Width", 0.0762, "")),
        dependents: vec![entry("TubeOD", 0.0762, "Width")],
        volume_before: Some(1.0e-5),
        volume_after: Some(2.0e-5),
        features_read: true,
        ..SetResult::default()
    };
    let change = Change::Value { value: 3.0, units: ValueUnits::Inch };
    let text = set_text(&spec(change), &done(SetAction::Edited, Ok(result))).unwrap();
    for part in [
        "Edited Width in doc-1 with the value 3 in.\n",
        "Now: Width = 0.076200000 m (3.000000 in), distance, no formula.\n",
        "Follows it directly (1):\n- TubeOD = 0.076200000 m (3.000000 in), distance, formula \
         \"Width\"\n",
        "Body volume: 1.000000e-5 m^3 (0.610237 in^3) before, 2.000000e-5 m^3 (1.220475 in^3) \
         after.\n",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("partial") && !text.contains("approximate"), "{text}");
    let coarse = SetResult {
        volume_before: None,
        volume_after: Some(2.0e-5),
        volume_accuracy: VolumeAccuracy::Approximate,
        ..SetResult::default()
    };
    let change = Change::Value { value: 3.0, units: ValueUnits::Inch };
    let text = set_text(&spec(change), &done(SetAction::Edited, Ok(coarse))).unwrap();
    let said = "Body volume after: 2.000000e-5 m^3 (1.220475 in^3) (approximate).\n";
    assert!(text.contains(said), "{text}");
}

#[test]
fn a_failed_feature_makes_the_change_an_error() {
    let result = SetResult { failed: vec!["Extrude 2".to_owned()], ..SetResult::default() };
    let edited = done(SetAction::Edited, Ok(result));
    let text = set_text(&spec(Change::Formula("4 in".into())), &edited).unwrap_err();
    assert!(text.contains("Failed features (1):\n- Extrude 2\n"), "{text}");
    assert!(text.contains("The feature list could not be read whole"), "{text}");
    assert!(text.contains("No body volume to compare."), "{text}");
}

#[test]
fn refusals_are_errors_in_words() {
    let path = vec!["Width".to_owned(), "TubeOD".to_owned(), "Width".to_owned()];
    let cases = [
        (VariableRefusal::Loop(path), "would close a loop: Width -> TubeOD -> Width. Nothing"),
        (VariableRefusal::HasFormula("Height".into()), "has the formula \"Height\""),
        (VariableRefusal::Units(2), "the units type of Width is 2 (angle); give it in \"deg\""),
        (
            VariableRefusal::SolidEdge(FormulaRefusal::Loop),
            "Solid Edge refused to edit Width with the formula \"TubeOD\": the formula of Width \
             would close a loop",
        ),
    ];
    for (refusal, expected) in cases {
        let formula = spec(Change::Formula("TubeOD".into()));
        let text = set_text(&formula, &done(SetAction::Edited, Err(refusal))).unwrap_err();
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn a_partial_scan_is_said() {
    let mut partial = done(SetAction::Added, Ok(SetResult::default()));
    partial.scan = Scan { read: 1000, total: Some(1500), dimensions: true };
    let text = set_text(&spec(Change::Formula("1 in".into())), &partial).unwrap();
    assert!(text.contains("The loop check was partial: it read 1000 of 1500 entries"), "{text}");
    assert!(text.starts_with("Added Width in doc-1 with the formula \"1 in\"."), "{text}");
}

#[test]
fn the_dry_run_says_what_would_be_set() {
    let text = set_summary(&spec(Change::Formula("Height / 2".into())));
    assert!(text.starts_with("Width in doc-1 would get the formula \"Height / 2\""), "{text}");
}

#[test]
fn sketch_names_are_listed_named_or_not() {
    let named = Named { drawn: Some(0.0508), value: Some(0.0762), formula_refused: None };
    let report = ConstraintReport {
        names: vec![
            NameDone {
                label: "diameter of element 1".to_owned(),
                name: "TubeOD".to_owned(),
                formula: Some("Width".to_owned()),
                outcome: Ok(named),
            },
            NameDone {
                label: "length of element 3".to_owned(),
                name: "Edge".to_owned(),
                formula: None,
                outcome: Err("its length is fixed by its loop's closure".to_owned()),
            },
        ],
        ..ConstraintReport::default()
    };
    let text = names_text(&report);
    for part in [
        "\nDimensions named (1):\n- diameter of element 1: TubeOD = Width, drawn 0.050800000 m, \
         now 0.076200000 m: the formula's size is kept (3.000000 in)",
        "\nDimensions not named (1):\n- length of element 3: Edge (its length is fixed by its \
         loop's closure)",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(names_text(&ConstraintReport::default()).is_empty());
}
