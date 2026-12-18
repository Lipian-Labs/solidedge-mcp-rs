// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_feature_suppress` against the scripted object model: the state by hand, a formula and
//! its removal, the new name, our own refusals before anything is put, each refusal code Solid
//! Edge raises, the re-reads afterwards, and that every handle outside the registry is
//! released on every path. Names and numbers are invented, except the codes and constants the
//! code under test compares.

use se_com::automation::{AutomationError, Value};

use super::super::{Registry, feature_suppress, part_new};
use super::fake::{Fake, disconnected, refused};
use super::variable::{closes_loop, name_exists, unknown_name, uses_itself};
use super::{STATUS_OK, model, step};
use crate::backend::features::FeatureStatus;
use crate::backend::formula::FormulaRefusal;
use crate::backend::modeling::suppress::{
    FeatureState, SuppressChange, SuppressDone, SuppressRefusal, SuppressResult, SuppressSpec,
    Troubled,
};
use crate::backend::modeling::{DocId, Registered};
use crate::backend::variable_set::EntryState;
use crate::backend::{BackendError, ErrorKind};

/// `FeatureStatusConstants`: failed and suppressed.
const STATUS_FAILED: i64 = 1_216_476_311;
const STATUS_SUPPRESSED: i64 = 1_216_476_313;
/// The units type of a number without a unit.
const SCALAR: i64 = 58;
/// The body's volume with the hole (the model's) and without it, cubic metres.
const WITH_HOLE: f64 = 2.5e-6;
const SOLID: f64 = 3.0e-6;

fn text(s: &str) -> Value {
    Value::Str(s.to_owned())
}

/// The modeling model plus a first model of two features, a base protrusion and `Hole_1`
/// (present, OK), whose suppress variable `Hole_1_Suppress` is 0 without a formula, and a
/// variable table of that entry and `NoHole` (0, no formula). Putting the suppress variable's
/// value suppresses the hole and gives the solid body's volume.
fn part() -> Fake {
    let mut f = model();
    f.val("models", "Count", Value::Int(1));
    f.obj("model", "Features", "mfeats");
    f.val("mfeats", "Count", Value::Int(2));
    f.obj("mfeats", "Item(1)", "base");
    f.obj("mfeats", "Item(2)", "hole");
    f.val("base", "Name", text("ExtrudedProtrusion_1"));
    f.val("hole", "Name", text("Hole_1"));
    f.val("hole", "Suppress", Value::Bool(false));
    f.val("hole", "Status", Value::Int(STATUS_OK));
    f.obj("hole", "SuppressVariable", "svar");
    f.obj("doc", "Variables", "vars");
    f.obj("vars", "Query", "list");
    f.val("list", "Count", Value::Int(2));
    f.obj("list", "Item(1)", "e1");
    f.obj("list", "Item(2)", "e2");
    f.val("e1", "DisplayName", text("NoHole"));
    f.val("e2", "DisplayName", text("Hole_1_Suppress"));
    f.obj("vars", "Translate(NoHole)", "nohole");
    f.val("svar", "DisplayName", text("Hole_1_Suppress"));
    for entry in ["e1", "e2", "nohole", "svar"] {
        f.val(entry, "Value", Value::Float(0.0));
        f.val(entry, "Formula", text(""));
        f.val(entry, "UnitsType", Value::Int(SCALAR));
    }
    f.effect(("svar", "Value"), ("hole", "Suppress"), Value::Bool(true));
    f.effect(("svar", "Value"), ("hole", "Status"), Value::Int(STATUS_SUPPRESSED));
    f.effect(("svar", "Value"), ("body", "Volume"), Value::Float(SOLID));
    f
}

/// A registry holding `doc-1`; the log starts empty.
fn parted(fake: &Fake) -> Registry {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    registry
}

fn spec(change: SuppressChange) -> SuppressSpec {
    SuppressSpec::new(DocId(1), "hole_1", change).unwrap()
}

fn run(fake: &Fake, spec: &SuppressSpec) -> Result<SuppressDone, BackendError> {
    step(fake, &mut parted(fake), |r, g| feature_suppress(r, g, spec))
}

/// The result of a change that was made.
fn made(fake: &Fake, change: SuppressChange) -> SuppressResult {
    run(fake, &spec(change)).unwrap().outcome.unwrap()
}

fn formula(text: &str) -> SuppressChange {
    SuppressChange::formula(text)
}

/// A feature that answered its flag and its status.
fn state(suppressed: bool, status: FeatureStatus) -> FeatureState {
    FeatureState { suppressed: Some(suppressed), status: Some(status) }
}

/// Every put that reached Solid Edge, in order.
fn puts(fake: &Fake) -> Vec<String> {
    fake.log().into_iter().filter(|l| l.starts_with("put ")).collect()
}

#[test]
fn suppressing_by_hand_puts_one_on_the_variable_of_the_feature_found_by_name() {
    let fake = part();
    let done = run(&fake, &spec(SuppressChange::State(true))).unwrap();
    assert_eq!((done.feature.as_str(), done.variable.as_str()), ("Hole_1", "Hole_1_Suppress"));
    assert_eq!(done.before, state(false, FeatureStatus::Ok));
    assert!(!done.scan.partial(), "{:?}", done.scan);
    assert_eq!(puts(&fake), ["put svar.Value=1"]);
    let result = done.outcome.unwrap();
    assert_eq!(result.after, state(true, FeatureStatus::Suppressed));
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn bringing_back_puts_zero() {
    let fake = part();
    made(&fake, SuppressChange::State(false));
    assert_eq!(puts(&fake), ["put svar.Value=0"]);
}

#[test]
fn clearing_the_formula_puts_back_the_value_the_variable_has() {
    for (value, put) in [(0.0, "put svar.Value=0"), (1.0, "put svar.Value=1")] {
        let mut fake = part();
        fake.val("svar", "Value", Value::Float(value));
        fake.val("svar", "Formula", text("NoHole"));
        made(&fake, SuppressChange::ClearFormula);
        assert_eq!(puts(&fake), [put], "value {value}");
    }
}

#[test]
fn the_variable_the_volumes_and_the_feature_list_are_reread_and_the_window_framed() {
    let fake = part();
    let result = made(&fake, SuppressChange::State(true));
    let variable = result.variable.unwrap();
    assert_eq!((variable.name.as_str(), variable.value), ("Hole_1_Suppress", Some(1.0)));
    assert_eq!((variable.formula.as_deref(), variable.units), (Some(""), Some(SCALAR)));
    assert_eq!((result.volume_before, result.volume_after), (Some(WITH_HOLE), Some(SOLID)));
    assert!(result.features_read && result.troubled.is_empty(), "{:?}", result.troubled);
    assert!(result.uses.is_empty() && result.rename_refused.is_none());
    let log = fake.log();
    let put = log.iter().position(|l| l == "put svar.Value=1").unwrap();
    let framed = log.iter().position(|l| l == "call view.Fit").unwrap();
    assert!(put < framed, "{log:?}");
}

#[test]
fn a_state_by_hand_for_a_variable_with_a_formula_is_refused_and_nothing_is_put() {
    let mut fake = part();
    fake.val("svar", "Formula", text("NoHole"));
    let done = run(&fake, &spec(SuppressChange::State(true))).unwrap();
    assert_eq!(done.outcome, Err(SuppressRefusal::HasFormula("NoHole".to_owned())));
    assert!(puts(&fake).is_empty(), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_variable_that_does_not_answer_its_formula_takes_no_state_by_hand() {
    let mut fake = part();
    fake.unset("svar", "Formula");
    let err = run(&fake, &spec(SuppressChange::State(true))).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert!(cause.contains("did not answer whether it has a formula"), "{cause}");
    assert!(puts(&fake).is_empty(), "{:?}", fake.log());
}

#[test]
fn a_formula_is_put_on_the_variable_and_what_it_uses_is_reread() {
    let fake = part();
    let result = made(&fake, formula(" NoHole "));
    assert_eq!(puts(&fake), ["put svar.Formula=NoHole"]);
    assert_eq!(result.variable.unwrap().formula.as_deref(), Some("NoHole"));
    let used = EntryState {
        name: "NoHole".to_owned(),
        value: Some(0.0),
        formula: Some(String::new()),
        units: Some(SCALAR),
    };
    assert_eq!((result.uses, result.more_uses), (vec![used], 0));
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn our_loop_check_refuses_a_formula_before_anything_is_put() {
    let mut fake = part();
    fake.val("e1", "Formula", text("Hole_1_Suppress * 1"));
    let done = run(&fake, &spec(formula("NoHole"))).unwrap();
    let path = ["Hole_1_Suppress", "NoHole", "Hole_1_Suppress"].map(str::to_owned).to_vec();
    assert_eq!(done.outcome, Err(SuppressRefusal::Loop(path)));
    assert!(puts(&fake).is_empty(), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn each_refusal_code_becomes_its_refusal_and_nothing_is_framed() {
    let codes: [(fn() -> AutomationError, FormulaRefusal); 4] = [
        (uses_itself, FormulaRefusal::UsesItself),
        (closes_loop, FormulaRefusal::Loop),
        (unknown_name, FormulaRefusal::UnknownName),
        (name_exists, FormulaRefusal::NameExists),
    ];
    for (error, refusal) in codes {
        let mut fake = part();
        fake.fail_put("svar", "Formula", error);
        let done = run(&fake, &spec(formula("IF(Width < 25 mm, 1, 0)"))).unwrap();
        assert_eq!(done.outcome, Err(SuppressRefusal::SolidEdge(refusal)));
        assert!(!fake.log().contains(&"call view.Fit".to_owned()), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"], "{refusal:?}");
    }
}

#[test]
fn any_other_refusal_of_the_put_fails_the_call_naming_the_member() {
    let mut fake = part();
    fake.refuse_put("svar", "Value");
    let err = run(&fake, &spec(SuppressChange::State(true))).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert!(cause.contains("SuppressVariable.Value (put) failed"), "{cause}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_new_name_is_put_after_the_change_and_read_back() {
    let mut fake = part();
    fake.effect(("svar", "VariableTableName"), ("svar", "DisplayName"), text("NoHole1"));
    let request = spec(SuppressChange::State(true)).renamed(Some("NoHole1")).unwrap();
    let done = run(&fake, &request).unwrap();
    assert_eq!(puts(&fake), ["put svar.Value=1", "put svar.VariableTableName=NoHole1"]);
    assert_eq!(done.variable, "Hole_1_Suppress");
    let result = done.outcome.unwrap();
    assert_eq!(result.variable.unwrap().name, "NoHole1");
    assert_eq!(result.rename_refused, None);
}

#[test]
fn the_name_the_variable_already_has_is_not_put_again() {
    let fake = part();
    let request = spec(SuppressChange::State(true)).renamed(Some("Hole_1_Suppress")).unwrap();
    run(&fake, &request).unwrap().outcome.unwrap();
    assert_eq!(puts(&fake), ["put svar.Value=1"]);
}

#[test]
fn a_new_name_another_entry_has_is_refused_before_anything_is_put() {
    let fake = part();
    let request = spec(SuppressChange::State(true)).renamed(Some("nohole")).unwrap();
    let done = run(&fake, &request).unwrap();
    assert_eq!(done.outcome, Err(SuppressRefusal::NameTaken("NoHole".to_owned())));
    assert!(puts(&fake).is_empty(), "{:?}", fake.log());
}

#[test]
fn a_name_solid_edge_refuses_is_reported_and_the_change_stays() {
    let mut fake = part();
    fake.fail_put("svar", "VariableTableName", name_exists);
    let request = spec(SuppressChange::State(true)).renamed(Some("NoHole1")).unwrap();
    let result = run(&fake, &request).unwrap().outcome.unwrap();
    let why = result.rename_refused.unwrap();
    assert!(why.contains("the name NoHole1 is already used"), "{why}");
    assert_eq!(result.after.suppressed, Some(true));
    assert_eq!(result.variable.unwrap().name, "Hole_1_Suppress");
}

#[test]
fn a_feature_that_is_now_neither_ok_nor_suppressed_is_named_with_its_status() {
    let mut fake = part();
    fake.val("feat", "Status", Value::Int(STATUS_FAILED));
    let result = made(&fake, SuppressChange::State(true));
    let failed = Troubled { name: "Protrusion 1".to_owned(), status: FeatureStatus::Failed };
    assert_eq!(result.troubled, [failed]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_suppressed_feature_of_the_list_is_no_trouble() {
    let mut fake = part();
    fake.val("feat", "Status", Value::Int(STATUS_SUPPRESSED));
    let result = made(&fake, SuppressChange::State(true));
    assert!(result.features_read && result.troubled.is_empty(), "{:?}", result.troubled);
}

#[test]
fn a_volume_that_cannot_be_read_is_no_body_and_not_an_error() {
    let mut fake = part();
    fake.no_effects_on("svar");
    fake.fail("body", "Volume", refused);
    let result = made(&fake, SuppressChange::State(true));
    assert_eq!((result.volume_before, result.volume_after), (None, None));
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_name_no_feature_has_is_not_found_and_nothing_is_put() {
    let fake = part();
    let request = SuppressSpec::new(DocId(1), "Hole_9", SuppressChange::State(true)).unwrap();
    let err = run(&fake, &request).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    let expected = "a feature named Hole_9 in doc-1 (its model has 2 feature(s))";
    assert!(err.to_string().contains(expected), "{err}");
    assert!(puts(&fake).is_empty(), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_part_without_a_model_has_no_feature_to_find() {
    let mut fake = part();
    fake.val("models", "Count", Value::Int(0));
    let err = run(&fake, &spec(SuppressChange::State(true))).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(err.to_string().contains("the part has no feature yet"), "{err}");
    assert!(!fake.log().iter().any(|l| l.contains("SuppressVariable")), "{:?}", fake.log());
}

#[test]
fn a_document_not_registered_is_not_found_and_nothing_is_read() {
    let fake = part();
    let request = SuppressSpec::new(DocId(4), "Hole_1", SuppressChange::State(true)).unwrap();
    let err = run(&fake, &request).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(fake.log().is_empty(), "{:?}", fake.log());
}

#[test]
fn a_disconnect_partway_clears_the_registry_and_leaves_no_live_handle() {
    let mut fake = part();
    fake.fail_put("svar", "Value", disconnected);
    let mut registry = parted(&fake);
    let request = spec(SuppressChange::State(true));
    let err = step(&fake, &mut registry, |r, g| feature_suppress(r, g, &request)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}
