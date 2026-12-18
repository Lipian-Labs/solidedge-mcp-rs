// SPDX-License-Identifier: MIT OR Apache-2.0
//! The alerts guard around the write tools.
//!
//! [`guard_writes`] wraps the handler of every tool in the router that is not annotated
//! read-only (the audit log's own rule, [`crate::audit`]), once, when the server is built and
//! before the audit wrapper, so a call runs: audit start line, alerts start check, tool,
//! alerts end check, audit end line. Which tools take `alerts` comes from their input schema
//! having the property, so a later tool that declares it is covered with no code here.
//!
//! One call: take a turn (shared, or alone for `alerts: "off"`; see `window`), read
//! `DisplayAlerts` and turn it on when it is off, then for `alerts: "off"` open an
//! [`OffWindow`] (refusing the call before the tool runs when alerts did not go off), run the
//! tool, and either close the window or read again and turn alerts on when they are off. The
//! sentences of whatever was turned on are added to the answer. A start check that cannot read
//! (not attached, Solid Edge not running) changes nothing and says nothing.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use rmcp::ErrorData;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::{DynCallToolHandler, ToolCallContext};
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock, Tool};
use serde_json::Value;

use super::guard::{self, AlertsArg, Fix, Seen};
use super::text;
use super::window::{self, AlertsState, BackendSwitch, OffWindow, Switch, Turn};
use crate::audit::is_audited;
use crate::backend::Backend;

/// A tool's handler as the router keeps it.
type Handler<S> = Arc<DynCallToolHandler<S>>;
/// What a handler answers.
type Response = Result<CallToolResponse, ErrorData>;
/// The future a handler returns.
type ResponseFuture<'a> = Pin<Box<dyn Future<Output = Response> + Send + 'a>>;

/// What every guarded call shares: the switch and the state.
#[derive(Clone)]
pub(crate) struct Guard {
    /// Reads and sets `DisplayAlerts`.
    pub(crate) switch: Arc<dyn Switch>,
    /// The turns and the owed restore.
    pub(crate) state: Arc<AlertsState>,
}

/// One guarded route: the guard, and whether the tool declares `alerts`.
struct Route {
    guard: Guard,
    declares: bool,
}

/// Wrap every tool of `router` that is not annotated read-only in the alerts guard over
/// `backend`. Called once, after the routes the mode leaves out were removed and before the
/// audit wrapper. The state the guarded tools share, `None` when no tool was wrapped.
pub(crate) fn guard_writes<S: Send + Sync + 'static>(
    router: &mut ToolRouter<S>,
    backend: &Arc<dyn Backend>,
) -> Option<Arc<AlertsState>> {
    let switch: Arc<dyn Switch> = Arc::new(BackendSwitch(Arc::clone(backend)));
    let guard = Guard { switch, state: Arc::default() };
    let mut wrapped = false;
    for route in router.map.values_mut() {
        if is_audited(&route.attr) {
            let declares = declares(&route.attr, guard::ALERTS_KEY);
            let shared = Arc::new(Route { guard: guard.clone(), declares });
            route.call = guarded_handler(Arc::clone(&route.call), shared);
            wrapped = true;
        }
    }
    wrapped.then_some(guard.state)
}

/// Whether `tool`'s input schema has the property `name`.
pub(crate) fn declares(tool: &Tool, name: &str) -> bool {
    tool.input_schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| properties.contains_key(name))
}

/// `inner` inside the guard.
fn guarded_handler<S: Send + Sync + 'static>(inner: Handler<S>, route: Arc<Route>) -> Handler<S> {
    Arc::new(move |context: ToolCallContext<'_, S>| {
        boxed(run(Arc::clone(&route), Arc::clone(&inner), context))
    })
}

/// `future` boxed the way the router keeps handler futures.
fn boxed<'a>(future: impl Future<Output = Response> + Send + 'a) -> ResponseFuture<'a> {
    Box::pin(future)
}

/// One guarded call: the argument first (a bad value is refused before anything is read),
/// then the guard; the tool is called (and so reads its arguments) only when the guard runs it.
async fn run<S>(route: Arc<Route>, inner: Handler<S>, context: ToolCallContext<'_, S>) -> Response {
    let ask = match guard::asked(context.arguments.as_ref(), route.declares) {
        Ok(ask) => ask,
        Err(text) => return Ok(refused(&[text]).into()),
    };
    guarded(&route.guard, ask, move || inner(context)).await
}

/// How a call runs between the checks: with its shared turn, or in a window with alerts off.
enum Span {
    /// Alerts left alone.
    Shared(Turn),
    /// Alerts off until the window closes.
    Off(OffWindow),
}

/// Run `handler` (which makes the tool's future) inside the guard, as `ask` asked.
pub(crate) async fn guarded<F: Future<Output = Response>>(
    guard: &Guard,
    ask: AlertsArg,
    handler: impl FnOnce() -> F,
) -> Response {
    let turn = match guard.state.take_turn(ask, guard.switch.wait_limit()).await {
        Ok(turn) => turn,
        Err(text) => return Ok(refused(&[text]).into()),
    };
    let seen = read(guard).await;
    let plan = guard::plan(ask, seen, guard.state.is_owed());
    let start = if plan.restore_first { restore(guard).await } else { Fix::Untouched };
    let span = if plan.turn_off {
        let opened = OffWindow::open(Arc::clone(&guard.switch), Arc::clone(&guard.state), turn);
        match opened.await {
            Ok(window) => Span::Off(window),
            Err(not) => {
                return Ok(refused(&guard::refusal(&not.reason, &start, &not.cleanup)).into());
            }
        }
    } else {
        Span::Shared(turn)
    };
    let response = handler().await;
    let (end, turned_off) = close(guard, span).await;
    with_notes(response, &guard::notes(&start, &end, turned_off))
}

/// End the span: close the window, or check once more. The fix, and whether alerts were off.
async fn close(guard: &Guard, span: Span) -> (Fix, bool) {
    match span {
        Span::Off(window) => (window.close(&guard.state).await, true),
        Span::Shared(turn) => {
            let fix = if guard::restore_at_end(read(guard).await) {
                restore(guard).await
            } else {
                Fix::Untouched
            };
            drop(turn);
            (fix, false)
        }
    }
}

/// Read `DisplayAlerts`; a read that shows them on settles an owed restore.
async fn read(guard: &Guard) -> Seen {
    let answer = window::blocking(&guard.switch, |switch| switch.read()).await;
    let seen = answer.as_ref().map_or(Seen::Unknown, Seen::of);
    if seen == Seen::On {
        guard.state.settle();
    }
    seen
}

/// Turn alerts on, read them back and remember how it went (also when this future is dropped
/// before the restore answered: the blocking task records it).
async fn restore(guard: &Guard) -> Fix {
    let state = Arc::clone(&guard.state);
    let work = move |switch: &dyn Switch| {
        let fix = window::restore(switch);
        state.record(&fix);
        fix
    };
    match window::blocking(&guard.switch, work).await {
        Some(fix) => fix,
        None => {
            let fix = Fix::Failed(text::STOPPED.to_owned());
            guard.state.record(&fix);
            fix
        }
    }
}

/// The error result of a refused call: `texts` as one text.
fn refused(texts: &[String]) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(texts.join(" "))])
}

/// `response` with `notes` added as one more text block, or appended to an error's message.
fn with_notes(response: Response, notes: &[String]) -> Response {
    if notes.is_empty() {
        return response;
    }
    let note = notes.join(" ");
    match response {
        Ok(CallToolResponse::Complete(mut result)) => {
            result.content.push(ContentBlock::text(note));
            Ok(result.into())
        }
        Err(mut error) => {
            error.message = format!("{} {note}", error.message).into();
            Err(error)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests;
