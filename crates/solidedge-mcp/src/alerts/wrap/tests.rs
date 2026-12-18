// SPDX-License-Identifier: MIT OR Apache-2.0
//! The guard's flow against a fake switch: every path of a call, also a handler that fails,
//! panics or is dropped. The wrapper on the router is tested through the server in
//! `tests/live_alerts.rs`.

use std::sync::Mutex;
use std::time::Duration;

use rmcp::model::ToolAnnotations;
use serde_json::{Map, json};

use super::*;
use crate::alerts::text::{
    BUSY_WITH_OTHERS, FOUND_OFF, OFF_FOR_CALL, not_restored, not_turned_off, reason,
};
use crate::backend::BackendError;

/// How long a call waits for its turn in these tests.
const WAIT: Duration = Duration::from_millis(200);
/// How often, and how far apart, a test looks for a restore made by a detached task.
const POLLS: (usize, Duration) = (200, Duration::from_millis(10));

/// What the fake holds and was asked.
#[derive(Debug, Default)]
struct Script {
    /// `DisplayAlerts`; `None`: not attached (a write attaches).
    alerts: Option<bool>,
    /// Every read answers busy.
    read_fails: bool,
    /// Turning alerts off answers busy.
    refuse_off: bool,
    /// How many of the next restores answer busy.
    refuse_on: usize,
    /// Every write that took, in order.
    writes: Vec<bool>,
}

#[derive(Debug, Default)]
struct Fake(Mutex<Script>);

fn busy() -> BackendError {
    BackendError::Busy { detail: "an invented call".to_owned() }
}

impl Switch for Fake {
    fn read(&self) -> Result<Option<bool>, BackendError> {
        let script = self.0.lock().unwrap();
        if script.read_fails { Err(busy()) } else { Ok(script.alerts) }
    }

    fn write(&self, on: bool) -> Result<(), BackendError> {
        let mut script = self.0.lock().unwrap();
        if !on && script.refuse_off {
            return Err(busy());
        }
        if on && script.refuse_on > 0 {
            script.refuse_on = script.refuse_on.saturating_sub(1);
            return Err(busy());
        }
        script.alerts = Some(on);
        script.writes.push(on);
        Ok(())
    }

    fn wait_limit(&self) -> Duration {
        WAIT
    }
}

fn fake(alerts: Option<bool>) -> Arc<Fake> {
    Arc::new(Fake(Mutex::new(Script { alerts, ..Script::default() })))
}

fn guard_of(fake: &Arc<Fake>) -> Guard {
    let switch: Arc<dyn Switch> = Arc::clone(fake) as Arc<dyn Switch>;
    Guard { switch, state: Arc::default() }
}

fn writes(fake: &Fake) -> Vec<bool> {
    fake.0.lock().unwrap().writes.clone()
}

fn alerts(fake: &Fake) -> Option<bool> {
    fake.0.lock().unwrap().alerts
}

/// A handler that answers which state it ran in.
fn tool(fake: &Arc<Fake>) -> impl FnOnce() -> std::future::Ready<Response> {
    let fake = Arc::clone(fake);
    move || {
        let text = format!("ran with alerts {:?}", alerts(&fake));
        std::future::ready(Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into()))
    }
}

fn texts(response: &Response) -> Vec<String> {
    match response {
        Ok(CallToolResponse::Complete(result)) => {
            result.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect()
        }
        Ok(other) => panic!("not a complete result: {other:?}"),
        Err(error) => vec![error.message.to_string()],
    }
}

fn is_error(response: &Response) -> bool {
    matches!(response, Ok(CallToolResponse::Complete(result)) if result.is_error == Some(true))
}

/// Wait until `check` holds for the fake: a detached task restores after the call is gone.
async fn eventually(fake: &Fake, check: impl Fn(&Script) -> bool) {
    for _ in 0..POLLS.0 {
        if check(&fake.0.lock().unwrap()) {
            return;
        }
        tokio::time::sleep(POLLS.1).await;
    }
    panic!("never happened: {:?}", fake.0.lock().unwrap());
}

#[tokio::test]
async fn alerts_on_at_the_start_are_left_alone() {
    let fake = fake(Some(true));
    let response = guarded(&guard_of(&fake), AlertsArg::On, tool(&fake)).await;
    assert_eq!(texts(&response), ["ran with alerts Some(true)"]);
    assert!(writes(&fake).is_empty());
}

#[tokio::test]
async fn alerts_off_at_the_start_are_turned_on_before_the_tool_runs_and_said() {
    let fake = fake(Some(false));
    let response = guarded(&guard_of(&fake), AlertsArg::On, tool(&fake)).await;
    assert_eq!(texts(&response), ["ran with alerts Some(true)", FOUND_OFF]);
    assert_eq!(writes(&fake), [true]);
}

#[tokio::test]
async fn alerts_off_asked_are_off_during_the_tool_and_on_after() {
    let fake = fake(Some(true));
    let response = guarded(&guard_of(&fake), AlertsArg::Off, tool(&fake)).await;
    assert_eq!(texts(&response), ["ran with alerts Some(false)", OFF_FOR_CALL]);
    assert_eq!(writes(&fake), [false, true]);
    assert_eq!(alerts(&fake), Some(true));
}

#[tokio::test]
async fn a_tool_that_fails_still_gets_alerts_back_on() {
    let fake = fake(Some(true));
    let failing = || async { Err(ErrorData::invalid_params("invented failure", None)) };
    let response = guarded(&guard_of(&fake), AlertsArg::Off, failing).await;
    assert_eq!(texts(&response), [format!("invented failure {OFF_FOR_CALL}")]);
    let error_result =
        || async { Ok(CallToolResult::error(vec![ContentBlock::text("invented")]).into()) };
    let response = guarded(&guard_of(&fake), AlertsArg::Off, error_result).await;
    assert!(is_error(&response));
    assert_eq!(texts(&response), ["invented", OFF_FOR_CALL]);
    assert_eq!(writes(&fake), [false, true, false, true]);
}

#[tokio::test]
async fn a_tool_that_panics_still_gets_alerts_back_on() {
    let fake = fake(Some(true));
    let guard = guard_of(&fake);
    let panicking = || async {
        if std::hint::black_box(true) {
            panic!("the invented tool panics");
        }
        Ok(CallToolResult::success(vec![]).into())
    };
    let call = tokio::spawn(async move { guarded(&guard, AlertsArg::Off, panicking).await });
    assert!(call.await.unwrap_err().is_panic());
    eventually(&fake, |s| s.writes == [false, true] && s.alerts == Some(true)).await;
}

#[tokio::test]
async fn a_dropped_call_still_gets_alerts_back_on() {
    let fake = fake(Some(true));
    let guard = guard_of(&fake);
    let state = Arc::clone(&guard.state);
    let stuck = || std::future::pending::<Response>();
    let call = tokio::spawn(async move { guarded(&guard, AlertsArg::Off, stuck).await });
    eventually(&fake, |s| s.alerts == Some(false)).await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    eventually(&fake, |s| s.writes == [false, true] && s.alerts == Some(true)).await;
    assert!(!state.is_owed());
}

#[tokio::test]
async fn a_restore_that_fails_is_said_and_owed_and_the_next_call_pays_it() {
    let fake = fake(Some(true));
    fake.0.lock().unwrap().refuse_on = 1;
    let guard = guard_of(&fake);
    let response = guarded(&guard, AlertsArg::Off, tool(&fake)).await;
    let failed = not_restored(&reason(&busy()));
    assert_eq!(texts(&response), ["ran with alerts Some(false)".to_owned(), failed]);
    assert!(guard.state.is_owed());
    assert_eq!(alerts(&fake), Some(false));
    let next = guarded(&guard, AlertsArg::On, tool(&fake)).await;
    assert_eq!(texts(&next), ["ran with alerts Some(true)", FOUND_OFF]);
    assert!(!guard.state.is_owed());
}

#[tokio::test]
async fn a_start_check_that_cannot_read_changes_nothing_and_says_nothing() {
    let detached = fake(None);
    let response = guarded(&guard_of(&detached), AlertsArg::On, tool(&detached)).await;
    assert_eq!(texts(&response), ["ran with alerts None"]);
    assert!(writes(&detached).is_empty());
    let busy_reads = fake(Some(false));
    busy_reads.0.lock().unwrap().read_fails = true;
    let response = guarded(&guard_of(&busy_reads), AlertsArg::On, tool(&busy_reads)).await;
    assert_eq!(texts(&response), ["ran with alerts Some(false)"]);
    assert!(writes(&busy_reads).is_empty());
}

#[tokio::test]
async fn alerts_that_cannot_be_turned_off_refuse_the_call_before_the_tool_runs() {
    let fake = fake(Some(true));
    fake.0.lock().unwrap().refuse_off = true;
    let ran = Arc::new(Mutex::new(false));
    let marker = Arc::clone(&ran);
    let marking = move || {
        *marker.lock().unwrap() = true;
        std::future::ready(Ok(CallToolResult::success(vec![]).into()))
    };
    let response = guarded(&guard_of(&fake), AlertsArg::Off, marking).await;
    assert!(is_error(&response));
    assert_eq!(texts(&response), [not_turned_off(&reason(&busy()))]);
    assert!(!*ran.lock().unwrap(), "the tool must not run");
    // The put may have got through, so alerts are turned on to be sure.
    assert_eq!(writes(&fake), [true]);
}

#[tokio::test]
async fn a_dry_run_turns_nothing_off() {
    let fake = fake(Some(true));
    let args = json!({"alerts": "off", "dry_run": true});
    let ask = guard::asked(args.as_object(), true).unwrap();
    let response = guarded(&guard_of(&fake), ask, tool(&fake)).await;
    assert_eq!(texts(&response), ["ran with alerts Some(true)"]);
    assert!(writes(&fake).is_empty());
}

#[tokio::test]
async fn a_call_with_alerts_off_waits_for_the_other_write_calls_then_gives_up() {
    let fake = fake(Some(true));
    let guard = guard_of(&fake);
    let other = guard.state.take_turn(AlertsArg::On, WAIT).await.unwrap();
    let response = guarded(&guard, AlertsArg::Off, tool(&fake)).await;
    assert!(is_error(&response));
    assert_eq!(texts(&response), [BUSY_WITH_OTHERS]);
    drop(other);
    let response = guarded(&guard, AlertsArg::Off, tool(&fake)).await;
    assert_eq!(texts(&response), ["ran with alerts Some(false)", OFF_FOR_CALL]);
}

#[test]
fn a_tool_declares_alerts_by_its_input_schema() {
    let schema = |value: Value| Arc::new(value.as_object().unwrap().clone());
    let with = Tool::new("se_invented", "An invented tool.", schema(json!({"properties": {}})));
    assert!(!declares(&with, guard::ALERTS_KEY));
    let alerts = json!({"properties": {"alerts": {"type": "string"}}});
    let with = Tool::new("se_invented", "An invented tool.", schema(alerts))
        .with_annotations(ToolAnnotations::new().read_only(false));
    assert!(declares(&with, guard::ALERTS_KEY));
    assert!(!declares(&Tool::new("se_invented", "An invented tool.", Arc::new(Map::new())), "x"));
}
