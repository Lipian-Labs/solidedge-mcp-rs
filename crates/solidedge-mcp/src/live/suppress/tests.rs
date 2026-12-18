// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_feature_suppress`'s arguments and text, without Solid Edge. Every name is invented;
//! expected text is written by hand.

use super::*;
use crate::backend::modeling::suppress::Troubled;
use crate::backend::modeling::{DocId, VolumeAccuracy};
use crate::backend::variable_set::{EntryState, Scan, UNITS_SCALAR};

fn reg() -> Registered {
    Registered { documents: vec![DocId(1)], ..Registered::default() }
}

fn args(suppressed: Option<bool>, formula: Option<&str>) -> FeatureSuppressArgs {
    FeatureSuppressArgs {
        document: "doc-1".to_owned(),
        feature: "hole_1".to_owned(),
        suppressed,
        formula: formula.map(str::to_owned),
        name: None,
        dry_run: None,
    }
}

fn spec(change: SuppressChange) -> SuppressSpec {
    SuppressSpec::new(DocId(1), "hole_1", change).unwrap()
}

fn state(suppressed: bool) -> FeatureState {
    let status = if suppressed { FeatureStatus::Suppressed } else { FeatureStatus::Ok };
    FeatureState { suppressed: Some(suppressed), status: Some(status) }
}

/// A scalar entry of the variable table.
fn entry(name: &str, value: f64, formula: &str) -> EntryState {
    EntryState {
        name: name.to_owned(),
        value: Some(value),
        formula: Some(formula.to_owned()),
        units: Some(UNITS_SCALAR),
    }
}

/// The answer for Hole_1, present before, with a complete scan.
fn done(outcome: Result<SuppressResult, SuppressRefusal>) -> SuppressDone {
    SuppressDone {
        feature: "Hole_1".to_owned(),
        variable: "Hole_1_Suppress".to_owned(),
        before: state(false),
        scan: Scan { read: 3, total: Some(3), dimensions: true },
        outcome,
    }
}

/// Hole_1 suppressed by hand: the volume grows back to the solid block's.
fn suppressed_result() -> SuppressResult {
    SuppressResult {
        after: state(true),
        variable: Some(entry("Hole_1_Suppress", 1.0, "")),
        volume_before: Some(1.0e-5),
        volume_after: Some(2.0e-5),
        features_read: true,
        ..SuppressResult::default()
    }
}

#[test]
fn exactly_one_of_a_state_or_a_formula_is_taken() {
    let by_hand = prepare_suppress(&args(Some(true), None), &reg()).unwrap();
    assert_eq!(by_hand.feature, "hole_1");
    assert_eq!(by_hand.change, SuppressChange::State(true));
    let formula = prepare_suppress(&args(None, Some(" NoHole ")), &reg()).unwrap();
    assert_eq!(formula.change, SuppressChange::Formula("NoHole".to_owned()));
    let cleared = prepare_suppress(&args(None, Some("")), &reg()).unwrap();
    assert_eq!(cleared.change, SuppressChange::ClearFormula);
    for (given, expected) in [
        (args(Some(false), Some("NoHole")), "not both"),
        (args(None, None), "Give `suppressed` (true or false), or `formula`"),
    ] {
        let err = prepare_suppress(&given, &reg()).unwrap_err();
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn the_document_the_feature_and_the_new_name_are_checked() {
    let other = FeatureSuppressArgs { document: "doc-7".to_owned(), ..args(Some(true), None) };
    assert!(prepare_suppress(&other, &reg()).unwrap_err().contains("No document doc-7"));
    let blank = FeatureSuppressArgs { feature: "  ".to_owned(), ..args(Some(true), None) };
    assert!(prepare_suppress(&blank, &reg()).unwrap_err().contains("`feature` must be"));
    let bad = FeatureSuppressArgs { name: Some("No Hole".to_owned()), ..args(Some(true), None) };
    assert!(prepare_suppress(&bad, &reg()).unwrap_err().contains("`name` must start with"));
    let named = FeatureSuppressArgs { name: Some("NoHole1".to_owned()), ..args(Some(true), None) };
    assert_eq!(prepare_suppress(&named, &reg()).unwrap().rename.as_deref(), Some("NoHole1"));
}

#[test]
fn the_dry_run_says_what_would_be_set() {
    for (change, expected) in [
        (SuppressChange::State(true), "hole_1 in doc-1 would be suppressed by hand"),
        (SuppressChange::State(false), "hole_1 in doc-1 would be brought back by hand"),
        (
            SuppressChange::formula("NoHole"),
            "The suppress variable of hole_1 in doc-1 would get the formula \"NoHole\" after a \
             check for loops",
        ),
        (SuppressChange::ClearFormula, "would lose its formula"),
    ] {
        let text = suppress_summary(&spec(change));
        assert!(text.contains(expected), "{expected}: {text}");
        assert!(!text.contains("renamed"), "{text}");
    }
    let named = spec(SuppressChange::State(true)).renamed(Some("NoHole1")).unwrap();
    assert!(suppress_summary(&named).ends_with("would be renamed to NoHole1."));
}

#[test]
fn a_suppression_by_hand_lists_the_states_the_variable_and_the_volumes() {
    let text = suppress_text(&spec(SuppressChange::State(true)), &done(Ok(suppressed_result())));
    let text = text.unwrap();
    for part in [
        "Suppressed Hole_1 in doc-1 by hand.\n",
        "Feature before: present, status OK. Now: suppressed, status suppressed.\n",
        "Suppress variable: Hole_1_Suppress = 1, scalar, no formula.\n",
        "Body volume: 1.000000e-5 m^3 (0.610237 in^3) before, 2.000000e-5 m^3 (1.220475 in^3) \
         after.\n",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    for absent in ["se_drives", "partial", "trouble", "renamed", "none read", "approximate"] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
    let coarse =
        SuppressResult { volume_accuracy: VolumeAccuracy::Approximate, ..suppressed_result() };
    let text = suppress_text(&spec(SuppressChange::State(true)), &done(Ok(coarse))).unwrap();
    let said = "Body volume: 1.000000e-5 m^3 (0.610237 in^3) (approximate) before, 2.000000e-5 \
                m^3 (1.220475 in^3) (approximate) after.\n";
    assert!(text.contains(said), "{text}");
}

#[test]
fn a_formula_lists_what_it_uses_and_points_at_the_variable_tool() {
    let result = SuppressResult {
        after: state(false),
        variable: Some(entry("Hole_1_Suppress", 0.0, "NoHole")),
        uses: vec![entry("NoHole", 0.0, "")],
        more_uses: 2,
        ..suppressed_result()
    };
    let text = suppress_text(&spec(SuppressChange::formula("NoHole")), &done(Ok(result))).unwrap();
    for part in [
        "Gave the suppress variable of Hole_1 in doc-1 the formula \"NoHole\": the feature is \
         suppressed when it gives 1 and present when it gives 0.\n",
        "Suppress variable: Hole_1_Suppress = 0, scalar, formula \"NoHole\".\n",
        "Its formula uses (1):\n- NoHole = 0, scalar, no formula\n",
        "... and 2 more not listed.\n",
        "se_variable_set on the variables the formula uses now switches the feature; se_drives \
         shows the chain.\n",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn a_missing_volume_is_no_body_and_not_an_error() {
    let result = SuppressResult { volume_after: None, ..suppressed_result() };
    let text = suppress_text(&spec(SuppressChange::State(true)), &done(Ok(result))).unwrap();
    assert!(
        text.contains("before, none read after.\nNo body volume was read. With the base"),
        "{text}"
    );
}

#[test]
fn a_feature_in_trouble_makes_the_change_an_error() {
    let troubled = vec![
        Troubled { name: "Round_1".to_owned(), status: FeatureStatus::Failed },
        Troubled { name: "Hole_2".to_owned(), status: FeatureStatus::Other(7) },
    ];
    let result = SuppressResult { troubled, ..suppressed_result() };
    let text = suppress_text(&spec(SuppressChange::State(true)), &done(Ok(result))).unwrap_err();
    assert!(text.starts_with("Suppressed Hole_1 in doc-1 by hand.\n"), "{text}");
    let listed = "Features now in trouble (2):\n- Round_1: failed\n- Hole_2: status 7\n";
    assert!(text.contains(listed), "{text}");
}

#[test]
fn the_new_name_is_said_given_kept_or_refused() {
    let request = spec(SuppressChange::State(true)).renamed(Some("NoHole1")).unwrap();
    let text = suppress_text(&request, &done(Ok(suppressed_result()))).unwrap();
    assert!(text.contains("was renamed from Hole_1_Suppress to NoHole1.\n"), "{text}");

    let same = spec(SuppressChange::State(true)).renamed(Some("Hole_1_Suppress")).unwrap();
    let text = suppress_text(&same, &done(Ok(suppressed_result()))).unwrap();
    assert!(text.contains("already had the name Hole_1_Suppress.\n"), "{text}");

    let why = Some(FormulaRefusal::NameExists.words("NoHole1"));
    let refused = SuppressResult { rename_refused: why, ..suppressed_result() };
    let text = suppress_text(&request, &done(Ok(refused))).unwrap_err();
    let expected = "The new name was refused: the name NoHole1 is already used by another";
    assert!(text.contains(expected), "{text}");
    assert!(text.contains("keeps the name Hole_1_Suppress; the change above was made."), "{text}");
}

#[test]
fn refusals_are_errors_in_words() {
    let path = ["Hole_1_Suppress", "NoHole", "Hole_1_Suppress"].map(str::to_owned).to_vec();
    let cases = [
        (
            SuppressRefusal::HasFormula("NoHole".into()),
            "the suppress variable of Hole_1 (Hole_1_Suppress) has the formula \"NoHole\". \
             Solid Edge would take a state set by hand and silently remove that formula.",
        ),
        (
            SuppressRefusal::Loop(path),
            "giving Hole_1_Suppress the formula \"NoHole\" would close a loop: Hole_1_Suppress \
             -> NoHole -> Hole_1_Suppress. Nothing was put.",
        ),
        (
            SuppressRefusal::NameTaken("Width".into()),
            "the name Width is already used by another variable or dimension of doc-1",
        ),
        (
            SuppressRefusal::SolidEdge(FormulaRefusal::Loop),
            "Solid Edge refused \"NoHole\" for Hole_1_Suppress: the formula of Hole_1_Suppress \
             would close a loop",
        ),
    ];
    for (refusal, expected) in cases {
        let request = spec(SuppressChange::formula("NoHole"));
        let text = suppress_text(&request, &done(Err(refusal))).unwrap_err();
        assert!(text.contains(expected), "{expected}: {text}");
        assert!(!text.contains("plain numbers in metres"), "{text}");
    }
}

#[test]
fn an_unknown_name_refusal_says_that_lengths_in_a_formula_are_metres() {
    let request = spec(SuppressChange::formula("IF(Width < 25 mm, 1, 0)"));
    let refusal = SuppressRefusal::SolidEdge(FormulaRefusal::UnknownName);
    let text = suppress_text(&request, &done(Err(refusal))).unwrap_err();
    assert!(text.contains("names a variable or dimension the document does not have"), "{text}");
    assert!(text.contains("lengths inside a formula are plain numbers in metres"), "{text}");
    assert!(text.contains("It keeps the old formula."), "{text}");
}

#[test]
fn a_partial_scan_is_said() {
    let mut partial = done(Ok(suppressed_result()));
    partial.scan = Scan { read: 1000, total: Some(1500), dimensions: true };
    let text = suppress_text(&spec(SuppressChange::State(true)), &partial).unwrap();
    assert!(text.contains("The loop check was partial: it read 1000 of 1500 entries"), "{text}");
}

#[test]
fn a_text_argument_is_capped_before_it_is_trimmed() {
    let padded = " ".repeat(4096);
    let err = prepare_suppress(&args(None, Some(&padded)), &reg()).unwrap_err();
    assert!(err.contains("`formula` is longer than 256 characters"), "{err}");
}

#[test]
fn a_new_name_is_refused_when_the_table_was_read_only_in_part() {
    let refusal = SuppressRefusal::NameUnchecked("HoleOff".to_owned());
    let err = suppress_text(&spec(SuppressChange::State(true)), &done(Err(refusal))).unwrap_err();
    assert!(err.contains("whether the name HoleOff is free is unknown"), "{err}");
    assert!(err.contains("Nothing was put."), "{err}");
}
