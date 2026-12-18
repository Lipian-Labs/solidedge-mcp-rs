// SPDX-License-Identifier: MIT OR Apache-2.0
//! The checks of `se_feature_suppress` without Solid Edge. Every name is invented.

use super::*;

fn spec(change: SuppressChange) -> Result<SuppressSpec, String> {
    SuppressSpec::new(DocId(1), " Hole_1 ", change)
}

#[test]
fn a_formula_argument_is_trimmed_and_a_blank_one_clears() {
    assert_eq!(SuppressChange::formula(" NoHole "), SuppressChange::Formula("NoHole".to_owned()));
    for blank in ["", "   ", "\t"] {
        assert_eq!(SuppressChange::formula(blank), SuppressChange::ClearFormula, "{blank:?}");
    }
}

#[test]
fn only_one_and_zero_are_ever_sent_for_a_state() {
    assert_eq!(SuppressChange::state_value(true), SUPPRESSED_VALUE);
    assert_eq!(SuppressChange::state_value(false), PRESENT_VALUE);
}

#[test]
fn a_request_keeps_the_trimmed_feature_name_and_no_new_name() {
    let spec = spec(SuppressChange::State(true)).unwrap();
    assert_eq!((spec.document, spec.feature.as_str()), (DocId(1), "Hole_1"));
    assert_eq!(spec.rename, None);
}

#[test]
fn a_feature_name_that_is_blank_too_long_or_holds_a_control_character_is_refused() {
    let long = "x".repeat(MAX_FEATURE_NAME_CHARS.saturating_add(1));
    for bad in ["", "  ", long.as_str(), "Hole\n1"] {
        let err = SuppressSpec::new(DocId(1), bad, SuppressChange::State(true)).unwrap_err();
        assert!(err.contains("`feature` must be a feature's name"), "{bad:?}: {err}");
    }
}

#[test]
fn a_formula_that_links_to_another_file_is_refused() {
    let err = spec(SuppressChange::formula("@other.par!Width")).unwrap_err();
    assert!(err.contains("links to another file"), "{err}");
}

#[test]
fn a_new_name_is_checked_like_a_variable_name() {
    let base = || spec(SuppressChange::State(false)).unwrap();
    assert_eq!(base().renamed(None).unwrap().rename, None);
    assert_eq!(base().renamed(Some(" NoHole ")).unwrap().rename.as_deref(), Some("NoHole"));
    for bad in ["", "1st", "No Hole", "No-Hole"] {
        let err = base().renamed(Some(bad)).unwrap_err();
        assert!(err.contains("`name` must start with a letter"), "{bad:?}: {err}");
    }
}

#[test]
fn a_formula_that_uses_the_new_name_is_refused() {
    let request = spec(SuppressChange::formula("IF(nohole > 0, 1, 0)")).unwrap();
    let err = request.renamed(Some("NoHole")).unwrap_err();
    assert!(err.contains("a variable cannot follow itself"), "{err}");
}

#[test]
fn the_flag_tells_the_state_and_the_status_stands_in_for_it() {
    let state = |suppressed, status| FeatureState { suppressed, status };
    for (given, expected) in [
        (state(Some(true), Some(FeatureStatus::Ok)), Some(true)),
        (state(Some(false), None), Some(false)),
        (state(None, Some(FeatureStatus::Suppressed)), Some(true)),
        (state(None, Some(FeatureStatus::Failed)), Some(false)),
        (state(None, None), None),
    ] {
        assert_eq!(given.is_suppressed(), expected, "{given:?}");
    }
}

#[test]
fn every_status_but_ok_and_suppressed_is_trouble() {
    for (status, expected) in [
        (FeatureStatus::Ok, false),
        (FeatureStatus::Suppressed, false),
        (FeatureStatus::Failed, true),
        (FeatureStatus::Warned, true),
        (FeatureStatus::RolledBack, true),
        (FeatureStatus::Other(7), true),
    ] {
        assert_eq!(in_trouble(status), expected, "{status:?}");
    }
}
