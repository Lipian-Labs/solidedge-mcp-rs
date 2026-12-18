// SPDX-License-Identifier: MIT OR Apache-2.0
//! Every sentence of the alerts guard, the `Alerts:` line of `se_status`, and the warning
//! written to stderr when nobody waits for an answer.

use serde_json::Value;

use crate::backend::{BackendError, ErrorKind};
use crate::output::Console;
use crate::server::SERVER_NAME;

/// Added to the answer when a check found alerts off and turned them on.
pub(crate) const FOUND_OFF: &str =
    "DisplayAlerts was off in Solid Edge and has been turned back on.";
/// The end of the answer of a call that ran with alerts off, once they are on again.
pub(crate) const OFF_FOR_CALL: &str = "Alerts were off for this call and are on again.";
/// The refusal of a write call while another one runs with alerts off.
pub(crate) const BUSY_WITH_ALERTS_OFF: &str = "Solid Edge is busy: another call is running with alerts off. Nothing was sent; try again \
     when it ends.";
/// The refusal of a call with `alerts: "off"` while other write calls still run.
pub(crate) const BUSY_WITH_OTHERS: &str = "Alerts could not be turned off: other write calls are still running. Nothing was sent; try \
     again when they end.";
/// Why a restore did not take: the read back still shows alerts off.
pub(crate) const STILL_OFF: &str = "Solid Edge still reports them off";
/// Why turning alerts off did not take: the read back still shows them on.
pub(crate) const STILL_ON: &str = "Solid Edge still reports them on";
/// Why alerts were not read: the backend is not attached to Solid Edge.
pub(crate) const NOT_ATTACHED: &str = "not attached to Solid Edge";
/// Why a step gave no answer: its blocking task stopped (panicked or was cancelled).
pub(crate) const STOPPED: &str = "the alerts check stopped unexpectedly";
/// The most characters of a refused `alerts` value shown back.
const MAX_SHOWN_CHARS: usize = 40;

/// The sentence of a restore that failed for `reason`.
pub(crate) fn not_restored(reason: &str) -> String {
    format!(
        "DisplayAlerts could not be turned back on ({reason}); the next write call turns it on."
    )
}

/// The refusal of a call whose alerts could not be turned off for `reason`.
pub(crate) fn not_turned_off(reason: &str) -> String {
    format!("Alerts could not be turned off ({reason}); nothing was sent.")
}

/// The refusal of an `alerts` value other than "on" and "off".
pub(crate) fn bad_value(given: &Value) -> String {
    let shown: String = given.to_string().chars().take(MAX_SHOWN_CHARS).collect();
    format!("`alerts` must be \"on\" or \"off\", not {shown}; nothing was sent.")
}

/// A backend error as the reason inside a sentence: its text without the final full stop.
pub(crate) fn reason(error: &BackendError) -> String {
    error.to_string().trim_end_matches('.').to_owned()
}

/// Whether `error` says Solid Edge is not running, so a put surely changed nothing.
pub(crate) fn is_not_running(error: &BackendError) -> bool {
    matches!(error.kind(), ErrorKind::NotRunning)
}

/// Whether a read of alerts that failed with `error` only means Solid Edge is gone, so there
/// is nothing to turn on.
pub(crate) fn is_gone(error: &BackendError) -> bool {
    matches!(error.kind(), ErrorKind::NotRunning | ErrorKind::Disconnected)
}

/// The `Alerts:` line of `se_status`, after the label: from a read of `DisplayAlerts` (`None`:
/// not attached) and whether a restore is owed since one failed.
pub(crate) fn status_line(read: &Result<Option<bool>, BackendError>, owed: bool) -> String {
    match read {
        Ok(Some(true)) => "on".to_owned(),
        Ok(Some(false)) => "off (a write call turns them back on)".to_owned(),
        Ok(None) => unknown(NOT_ATTACHED, owed),
        Err(error) => unknown(&reason(error), owed),
    }
}

/// "unknown (reason)", saying a restore is owed when one is.
fn unknown(reason: &str, owed: bool) -> String {
    if owed {
        format!(
            "unknown ({reason}); a restore failed earlier, so the next write call turns them on"
        )
    } else {
        format!("unknown ({reason})")
    }
}

/// Write a warning about alerts to stderr, as `serve` writes its start-up warnings. For what
/// no answer can carry: the check after attaching, a restore of a dropped call, shutdown.
pub(crate) fn warn(text: &str) {
    Console::std().err(&format!("{SERVER_NAME}: warning: {text}"));
}

#[cfg(test)]
mod tests;
