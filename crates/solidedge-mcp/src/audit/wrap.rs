// SPDX-License-Identifier: MIT OR Apache-2.0
//! The audit around the write tools.
//!
//! [`audit_writes`] wraps the handler of every tool in the router that is not annotated
//! read-only, once, when the server is built: the wrapper writes the start line, then runs the
//! tool (from reading its arguments on), then writes the end line. Which tools are audited comes
//! from one place, each tool's own `read_only_hint`: a new write tool is audited without a line
//! of its own, and a tool with no annotation counts as a write.
//!
//! A start line that cannot be written refuses the call before the tool reads its arguments. An
//! end line that cannot be written cannot undo the call: the answer gets one more sentence. Both
//! lines are written on tokio's blocking pool, so a slow disk does not stall the runtime thread;
//! the start line is awaited before the tool runs, and the end line after it answered.
//!
//! The outcome: arguments that do not fit the tool's input are `refused` (rmcp rejects them
//! before the tool runs); an error result is `error`, because from here a refusal before
//! anything was sent and a failure after look the same; a normal answer is `dry_run` when the
//! arguments asked for one, else `done`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use rmcp::ErrorData;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::{DynCallToolHandler, ToolCallContext};
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock, Tool};
use serde_json::{Map, Value};

use super::record::{self, Ending, Outcome};
use super::target::{AUDIT_ENV, AuditSetting};
use super::writer::{AuditError, AuditLog};
use crate::mode::Mode;

/// A tool's handler as the router keeps it.
type Handler<S> = Arc<DynCallToolHandler<S>>;
/// What a handler answers.
type Response = Result<CallToolResponse, ErrorData>;
/// The future a handler returns.
type ResponseFuture<'a> = Pin<Box<dyn Future<Output = Response> + Send + 'a>>;

/// Wrap every tool of `router` that is not annotated read-only so its calls are recorded in the
/// folder of `setting`, as a server in `mode`. Nothing is wrapped when the log is off. Called
/// once, after the routes the mode leaves out were removed.
pub(crate) fn audit_writes<S: Send + Sync + 'static>(
    router: &mut ToolRouter<S>,
    setting: &AuditSetting,
    mode: Mode,
) {
    let AuditSetting::Folder(folder) = setting else {
        return;
    };
    let log = Arc::new(AuditLog::new(folder, mode));
    for route in router.map.values_mut() {
        if is_audited(&route.attr) {
            route.call = audited(Arc::clone(&route.call), Arc::clone(&log));
        }
    }
}

/// Whether calls of `tool` are recorded: unless it is annotated read-only.
pub(crate) fn is_audited(tool: &Tool) -> bool {
    tool.annotations.as_ref().and_then(|a| a.read_only_hint) != Some(true)
}

/// `inner` with the start line before and the end line after.
fn audited<S: Send + Sync + 'static>(inner: Handler<S>, log: Arc<AuditLog>) -> Handler<S> {
    Arc::new(move |context: ToolCallContext<'_, S>| {
        boxed(run(Arc::clone(&log), Arc::clone(&inner), context))
    })
}

/// `future` boxed the way the router keeps handler futures.
fn boxed<'a>(future: impl Future<Output = Response> + Send + 'a) -> ResponseFuture<'a> {
    Box::pin(future)
}

/// One recorded call: the start line, then the tool, then the end line.
async fn run<S>(
    log: Arc<AuditLog>,
    inner: Handler<S>,
    context: ToolCallContext<'_, S>,
) -> Response {
    let tool = context.name.clone();
    let args = context.arguments.clone().unwrap_or_default();
    let (writer, name, copied) = (Arc::clone(&log), tool.clone(), args.clone());
    let started = match blocking(move || writer.start(&name, &copied)).await {
        Ok(started) => started,
        Err(failure) => return Ok(refusal(&log, &failure).into()),
    };
    let response = inner(context).await;
    let ended = ending(&tool, &args, &response);
    let writer = Arc::clone(&log);
    match blocking(move || writer.end(&started, &ended)).await {
        Ok(()) => response,
        Err(failure) => with_note(response, &unfinished(&log, &failure)),
    }
}

/// Why a line was not written: the writer failed, or its blocking task stopped.
#[derive(Debug)]
enum LogFailure {
    /// The writer's error.
    Write(AuditError),
    /// The blocking task panicked or was cancelled.
    Stopped(tokio::task::JoinError),
}

impl fmt::Display for LogFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write(err) => write!(f, "{err}"),
            Self::Stopped(err) => write!(f, "the log writer stopped unexpectedly: {err}"),
        }
    }
}

/// Run a write of the log on tokio's blocking pool and wait for it.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AuditError> + Send + 'static,
) -> Result<T, LogFailure> {
    match tokio::task::spawn_blocking(work).await {
        Ok(written) => written.map_err(LogFailure::Write),
        Err(stopped) => Err(LogFailure::Stopped(stopped)),
    }
}

/// How the call ended, from its arguments and the answer.
fn ending(tool: &str, args: &Map<String, Value>, response: &Response) -> Ending {
    match response {
        Err(error) => Ending::new(Outcome::Refused, &error.message),
        Ok(CallToolResponse::Complete(result)) => {
            Ending::new(result_outcome(tool, args, result), first_text(result))
        }
        Ok(_) => Ending::new(Outcome::Done, ""),
    }
}

/// The outcome of a call the tool answered.
fn result_outcome(tool: &str, args: &Map<String, Value>, result: &CallToolResult) -> Outcome {
    if result.is_error == Some(true) {
        Outcome::Error
    } else if record::is_dry_run(tool, args) {
        Outcome::DryRun
    } else {
        Outcome::Done
    }
}

/// The first text block of a result, empty when there is none.
fn first_text(result: &CallToolResult) -> &str {
    result.content.iter().find_map(|c| c.as_text().map(|t| t.text.as_str())).unwrap_or("")
}

/// The error result of a call refused because its start line could not be written.
fn refusal(log: &AuditLog, err: &dyn fmt::Display) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!(
        "Refused, and nothing was done: this call could not be recorded in the audit log in {} \
         ({err}). Make that folder writable, or set {AUDIT_ENV} to a folder that can be written \
         and restart the server.",
        log.folder().display()
    ))])
}

/// The sentence added when the end line could not be written.
fn unfinished(log: &AuditLog, err: &dyn fmt::Display) -> String {
    format!(
        "The call ran, but the audit log in {} could not record how it ended ({err}).",
        log.folder().display()
    )
}

/// `response` with `note` added: one more text block, or appended to an error's message.
fn with_note(response: Response, note: &str) -> Response {
    match response {
        Ok(CallToolResponse::Complete(mut result)) => {
            result.content.push(ContentBlock::text(note.to_owned()));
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
