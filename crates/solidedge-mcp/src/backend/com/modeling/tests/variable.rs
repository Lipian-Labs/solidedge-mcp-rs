// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variable_set` and the dimension names of `se_sketch` against the scripted object model:
//! add and edit, our own loop check, each refusal code Solid Edge raises, a value for an entry
//! with a formula, the re-reads afterwards, and that every handle outside the registry is
//! released on every path. Names and numbers are invented, except the codes and constants the
//! code under test compares.

use se_com::automation::{AutomationError, Value};

use super::super::{Registry, part_new, sketch, variable_set};
use super::fake::{Fake, disconnected, refused};
use super::{DIAMETER, model, ring, step};
use crate::backend::constraints::DIM_DRIVING;
use crate::backend::formula::FormulaRefusal;
use crate::backend::modeling::{DocId, Registered, SketchSpec};
use crate::backend::variable_set::{
    Change, DimensionName, NameKind, SetAction, ValueUnits, VariableRefusal, VariableSetDone,
    VariableSetSpec,
};
use crate::backend::{BackendError, ErrorKind};

mod limits;
mod marks;

/// Metres per inch.
const IN: f64 = 0.0254;
/// `FeatureStatusConstants`: failed.
const STATUS_FAILED: i64 = 1_216_476_311;

fn exception(scode: u32) -> AutomationError {
    AutomationError::Exception {
        member: "x".to_owned(),
        source: None,
        description: None,
        code: 0,
        scode: scode as i32,
    }
}

pub(super) fn uses_itself() -> AutomationError {
    exception(0x8001_0019)
}

pub(super) fn closes_loop() -> AutomationError {
    exception(0x8001_0007)
}

pub(super) fn unknown_name() -> AutomationError {
    exception(0x8001_0006)
}

pub(super) fn name_exists() -> AutomationError {
    exception(0x8001_0005)
}

/// The modeling model plus a variable table of two entries, Width (2 in, no formula) and the
/// dimension TubeOD (formula `Width`); editing anything makes both 3 in and the body bigger.
fn table() -> Fake {
    let mut f = model();
    f.obj("doc", "Variables", "vars");
    f.obj("vars", "Query", "list");
    f.val("list", "Count", Value::Int(2));
    f.obj("list", "Item(1)", "e1");
    f.obj("list", "Item(2)", "e2");
    f.val("e1", "DisplayName", Value::Str("Width".to_owned()));
    f.val("e1", "Formula", Value::Str(String::new()));
    f.val("e2", "DisplayName", Value::Str("TubeOD".to_owned()));
    f.val("e2", "Formula", Value::Str("Width".to_owned()));
    f.obj("vars", "Translate(Width)", "width");
    f.obj("vars", "Translate(TubeOD)", "tubeod");
    for (entry, formula) in [("width", ""), ("tubeod", "Width")] {
        f.val(entry, "Value", Value::Float(2.0 * IN));
        f.val(entry, "Formula", Value::Str(formula.to_owned()));
        f.val(entry, "UnitsType", Value::Int(1));
        f.effect(("vars", "Edit"), (entry, "Value"), Value::Float(3.0 * IN));
    }
    f.val("vars", "Edit", Value::Empty);
    f.obj("vars", "Add", "added");
    f.val("models", "Count", Value::Int(1));
    f.effect(("vars", "Edit"), ("body", "Volume"), Value::Float(5.0e-6));
    f
}

/// A registry holding `doc-1`; the log starts empty.
fn registered(fake: &Fake) -> Registry {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    registry
}

fn set(fake: &Fake, name: &str, change: Change) -> Result<VariableSetDone, BackendError> {
    let mut registry = registered(fake);
    let spec = VariableSetSpec::new(DocId(1), name, change).unwrap();
    step(fake, &mut registry, |r, g| variable_set(r, g, &spec))
}

fn formula(text: &str) -> Change {
    Change::Formula(text.to_owned())
}

fn inches(value: f64) -> Change {
    Change::Value { value, units: ValueUnits::Inch }
}

/// Whether Add or Edit reached Solid Edge.
fn sent(fake: &Fake) -> bool {
    fake.log().iter().any(|l| l.starts_with("call vars.Add") || l.starts_with("call vars.Edit"))
}

fn position(log: &[String], line: &str) -> usize {
    log.iter().position(|l| l == line).unwrap_or_else(|| panic!("no {line:?} in {log:?}"))
}

#[test]
fn a_new_name_is_added_with_its_text_and_read_back() {
    let mut fake = table();
    fake.obj("vars", "Translate(Height)", "height");
    fake.val("height", "Value", Value::Float(0.05));
    fake.val("height", "Formula", Value::Str(String::new()));
    let change = Change::Value { value: 50.0, units: ValueUnits::Millimetre };
    let done = set(&fake, "Height", change).unwrap();
    assert_eq!((done.name.as_str(), done.action), ("Height", SetAction::Added));
    let log = fake.log();
    let added = position(&log, "call vars.Add(Height,50 mm,1)");
    // The scan was complete, so the new name was not looked up before it was added.
    assert!(position(&log, "call vars.Translate(Height)") > added, "{log:?}");
    let result = done.outcome.unwrap();
    assert_eq!(result.entry.unwrap().value, Some(0.05));
    assert!(result.dependents.is_empty());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn an_existing_name_is_edited_with_the_table_spelling() {
    let fake = table();
    let done = set(&fake, "width", inches(3.0)).unwrap();
    assert_eq!((done.name.as_str(), done.action), ("Width", SetAction::Edited));
    assert!(fake.log().contains(&"call vars.Edit(Width,3 in)".to_owned()), "{:?}", fake.log());
    let result = done.outcome.unwrap();
    let entry = result.entry.unwrap();
    assert_eq!((entry.value, entry.units), (Some(3.0 * IN), Some(1)));
    assert_eq!(result.dependents.len(), 1);
    let tube = &result.dependents[0];
    assert_eq!((tube.name.as_str(), tube.value), ("TubeOD", Some(3.0 * IN)));
    assert_eq!(tube.formula.as_deref(), Some("Width"));
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn the_body_volume_is_read_before_and_after_and_the_window_framed() {
    let fake = table();
    let result = set(&fake, "Width", formula("3 in")).unwrap().outcome.unwrap();
    assert_eq!((result.volume_before, result.volume_after), (Some(2.5e-6), Some(5.0e-6)));
    assert!(result.features_read && result.failed.is_empty(), "{result:?}");
    let log = fake.log();
    let edited = position(&log, "call vars.Edit(Width,3 in)");
    assert!(position(&log, "call view.Fit") > edited, "{log:?}");
}

#[test]
fn a_failed_feature_is_named() {
    let mut fake = table();
    fake.val("feat", "Status", Value::Int(STATUS_FAILED));
    let result = set(&fake, "Width", formula("3 in")).unwrap().outcome.unwrap();
    assert_eq!(result.failed, ["Protrusion 1"]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn our_loop_check_refuses_before_anything_is_sent() {
    let fake = table();
    let done = set(&fake, "Width", formula("TubeOD * 2")).unwrap();
    let path = ["Width", "TubeOD", "Width"].map(str::to_owned).to_vec();
    assert_eq!(done.outcome, Err(VariableRefusal::Loop(path)));
    assert!(!done.scan.partial());
    assert!(!sent(&fake), "{:?}", fake.log());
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
        let mut fake = table();
        fake.fail("vars", "Edit", error);
        let done = set(&fake, "Width", formula("Depth")).unwrap();
        assert_eq!(done.outcome, Err(VariableRefusal::SolidEdge(refusal)));
        assert!(!fake.log().contains(&"call view.Fit".to_owned()), "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"], "{refusal:?}");
    }
}

#[test]
fn a_refused_add_keeps_its_code() {
    let mut fake = table();
    fake.fail("vars", "Add", name_exists);
    let done = set(&fake, "Height", formula("Width / 2")).unwrap();
    assert_eq!(done.action, SetAction::Added);
    assert_eq!(done.outcome, Err(VariableRefusal::SolidEdge(FormulaRefusal::NameExists)));
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn any_other_refusal_fails_the_call_naming_the_member() {
    let mut fake = table();
    fake.fail("vars", "Edit", refused);
    let err = set(&fake, "Width", formula("4 in")).unwrap_err();
    let BackendError::Failed { cause } = &err else { panic!("{err:?}") };
    assert!(cause.contains("Variables.Edit failed"), "{cause}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_value_for_an_entry_with_a_formula_is_refused_naming_it() {
    let fake = table();
    let done = set(&fake, "TubeOD", inches(2.5)).unwrap();
    assert_eq!(done.outcome, Err(VariableRefusal::HasFormula("Width".to_owned())));
    assert!(!sent(&fake), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_value_of_another_units_type_is_refused() {
    let mut fake = table();
    fake.val("width", "UnitsType", Value::Int(2));
    let done = set(&fake, "Width", inches(2.5)).unwrap();
    assert_eq!(done.outcome, Err(VariableRefusal::Units(2)));
    assert!(!sent(&fake), "{:?}", fake.log());
}

#[test]
fn a_new_name_gets_the_units_type_of_what_it_is() {
    let value = |value, units| Change::Value { value, units };
    for (change, units, call) in [
        (value(30.0, ValueUnits::Degree), None, "call vars.Add(Height,30 deg,2)"),
        (value(4.0, ValueUnits::Scalar), None, "call vars.Add(Height,4,58)"),
        (formula("Bend / 2"), Some(ValueUnits::Degree), "call vars.Add(Height,Bend / 2,2)"),
        (formula("Bend / 2"), None, "call vars.Add(Height,Bend / 2,1)"),
    ] {
        let fake = table();
        let mut registry = registered(&fake);
        let spec = VariableSetSpec::new(DocId(1), "Height", change).unwrap().with_units(units);
        step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap();
        position(&fake.log(), call);
    }
}

#[test]
fn units_given_with_a_formula_must_suit_an_existing_entry() {
    let fake = table();
    let mut registry = registered(&fake);
    let spec = VariableSetSpec::new(DocId(1), "Width", formula("Other / 2"))
        .unwrap()
        .with_units(Some(ValueUnits::Degree));
    let done = step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap();
    assert_eq!(done.outcome, Err(VariableRefusal::Units(1)));
    assert!(!sent(&fake), "{:?}", fake.log());
}

#[test]
fn without_the_query_the_scan_is_partial_and_a_new_name_is_looked_up_first() {
    let mut fake = table();
    fake.unset("vars", "Query");
    fake.val("vars", "Count", Value::Int(1));
    fake.obj("vars", "Item(1)", "e1");
    let done = set(&fake, "Height", formula("Width / 2")).unwrap();
    assert!(done.scan.partial() && !done.scan.dimensions, "{:?}", done.scan);
    assert_eq!(done.action, SetAction::Added);
    let log = fake.log();
    let looked = position(&log, "call vars.Translate(Height)");
    assert!(looked < position(&log, "call vars.Add(Height,Width / 2,1)"), "{log:?}");
}

#[test]
fn a_document_not_registered_is_not_found_and_nothing_is_read() {
    let fake = table();
    let spec = VariableSetSpec::new(DocId(4), "Width", formula("1 in")).unwrap();
    let err = step(&fake, &mut registered(&fake), |r, g| variable_set(r, g, &spec)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::NotFound);
    assert!(fake.log().is_empty(), "{:?}", fake.log());
}

#[test]
fn a_disconnect_partway_clears_the_registry_and_leaves_no_live_handle() {
    let mut fake = table();
    fake.fail("vars", "Edit", disconnected);
    let mut registry = registered(&fake);
    let spec = VariableSetSpec::new(DocId(1), "Width", formula("4 in")).unwrap();
    let err = step(&fake, &mut registry, |r, g| variable_set(r, g, &spec)).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}

/// The ring sketch with its circle's diameter named TubeOD, following Width.
fn named_ring() -> SketchSpec {
    let name = DimensionName {
        element: 0,
        kind: NameKind::Diameter,
        name: "TubeOD".to_owned(),
        formula: Some("Width".to_owned()),
    };
    ring(DocId(1), true).with_names(vec![name]).unwrap()
}

fn sketch_named(fake: &Fake) -> crate::backend::modeling::SketchDone {
    let mut registry = registered(fake);
    step(fake, &mut registry, |r, g| sketch(r, g, &named_ring())).unwrap()
}

#[test]
fn a_named_dimension_gets_its_name_then_its_formula_once_driving() {
    let mut fake = model();
    fake.effect(("diam", "Formula"), ("diam", "Value"), Value::Float(2.0 * IN));
    let done = sketch_named(&fake);
    let log = fake.log();
    let driving = position(&log, "put diam.Constraint=true");
    let named = position(&log, "put diam.VariableTableName=TubeOD");
    let formula = position(&log, "put diam.Formula=Width");
    assert!(driving < named && named < formula, "{log:?}");
    let names = &done.constraints.names;
    assert_eq!(names.len(), 1, "{names:?}");
    let given = names[0].outcome.as_ref().unwrap();
    assert_eq!((given.drawn, given.value), (Some(DIAMETER), Some(2.0 * IN)));
    assert!(given.resized() && given.formula_refused.is_none());
    let diameter = done.constraints.dimensions.iter().find(|d| d.label.starts_with("diameter"));
    assert_eq!(diameter.unwrap().status, Some(DIM_DRIVING));
    assert_eq!(fake.live_names(), ["axis", "doc", "profile"]);
}

#[test]
fn a_refused_formula_keeps_the_name_and_says_why() {
    let mut fake = model();
    fake.refuse_put("diam", "Formula");
    let done = sketch_named(&fake);
    let given = done.constraints.names[0].outcome.as_ref().unwrap();
    let why = given.formula_refused.as_deref().unwrap();
    assert!(why.contains("Dimension.Formula (put) failed"), "{why}");
    assert!(!given.resized());
}

#[test]
fn a_refused_name_is_reported_and_no_formula_is_sent() {
    let mut fake = model();
    fake.refuse_put("diam", "VariableTableName");
    let done = sketch_named(&fake);
    let why = done.constraints.names[0].outcome.as_ref().unwrap_err();
    assert!(why.starts_with("the name was refused"), "{why}");
    assert!(!fake.log().iter().any(|l| l.starts_with("put diam.Formula")), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["axis", "doc", "profile"]);
}

#[test]
fn a_name_whose_dimension_was_removed_is_reported_not_named() {
    let mut fake = model();
    fake.val("diam", "Value", Value::Float(DIAMETER * 3.0));
    let done = sketch_named(&fake);
    let names = &done.constraints.names;
    assert_eq!(names.len(), 1, "{names:?}");
    let why = names[0].outcome.as_ref().unwrap_err();
    assert!(why.starts_with("its dimension was not added: it measured"), "{why}");
    assert!(!fake.log().iter().any(|l| l.contains("VariableTableName=")), "{:?}", fake.log());
}
