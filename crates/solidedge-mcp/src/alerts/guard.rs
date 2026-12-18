// SPDX-License-Identifier: MIT OR Apache-2.0
//! The guard's decisions, as plain functions with no COM and no async: what a call asks of the
//! alerts, what a read of `DisplayAlerts` showed, what happens before and after the tool runs,
//! and which sentences the answer gets.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::text;

/// The name of the argument; a tool whose input schema has it takes it ([`asked`]).
pub(crate) const ALERTS_KEY: &str = "alerts";
/// The flag of a dry run, which never turns alerts off.
const DRY_RUN_KEY: &str = "dry_run";
/// The value that turns alerts off.
const OFF: &str = "off";
/// The value that leaves alerts on.
const ON: &str = "on";

/// The `alerts` argument of the tools that declare it (`se_open`, `se_call`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlertsArg {
    /// Solid Edge asks its questions as usual (the default).
    #[default]
    On,
    /// No question dialogs during this call only; they are on again when it ends.
    Off,
}

/// What a call asks of the alerts, from its raw arguments: off only for `"off"` sent to a tool
/// that `declares` the argument, and never for a dry run. A tool that does not declare it
/// ignores it, as it ignores any argument it does not take.
///
/// # Errors
///
/// The refusal text for a value other than "on", "off" or null.
pub(crate) fn asked(
    args: Option<&Map<String, Value>>,
    declares: bool,
) -> Result<AlertsArg, String> {
    let Some(args) = args.filter(|_| declares) else {
        return Ok(AlertsArg::On);
    };
    let ask = match args.get(ALERTS_KEY) {
        None | Some(Value::Null) => AlertsArg::On,
        Some(Value::String(value)) if value == ON => AlertsArg::On,
        Some(Value::String(value)) if value == OFF => AlertsArg::Off,
        Some(other) => return Err(text::bad_value(other)),
    };
    let dry_run = args.get(DRY_RUN_KEY).and_then(Value::as_bool) == Some(true);
    Ok(if dry_run { AlertsArg::On } else { ask })
}

/// What one read of `DisplayAlerts` showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    /// Alerts are on.
    On,
    /// Alerts are off.
    Off,
    /// Not read: not attached, Solid Edge not running, busy, or the read failed.
    Unknown,
}

impl Seen {
    /// What a read answered (`Ok(None)`: not attached).
    pub(crate) fn of<E>(read: &Result<Option<bool>, E>) -> Self {
        match read {
            Ok(Some(true)) => Self::On,
            Ok(Some(false)) => Self::Off,
            Ok(None) | Err(_) => Self::Unknown,
        }
    }
}

/// What the guard does before the tool runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
    /// Turn alerts on first: the start check found them off.
    pub(crate) restore_first: bool,
    /// Turn them off for this call.
    pub(crate) turn_off: bool,
}

/// The plan of a call that asked `ask` when the start check saw `seen`. Alerts found off are
/// turned on whatever the call asked: a call that turns them off then does so itself, and the
/// answer says both. A start check that could not read changes nothing (Solid Edge may not be
/// there; the tool reports its own error), but a call that asked for alerts off still tries,
/// and is refused when that fails.
///
/// When a restore is `owed` (an earlier one failed) and this read shows nothing, the restore is
/// tried anyway: alerts may still be off, and a read that cannot answer must not hide that.
pub(crate) fn plan(ask: AlertsArg, seen: Seen, owed: bool) -> Plan {
    let restore_first = seen == Seen::Off || (owed && seen == Seen::Unknown);
    Plan { restore_first, turn_off: ask == AlertsArg::Off }
}

/// Whether the end check of a call that left alerts alone turns them on: when it saw them off.
/// (A call that turned them off always turns them on again, without reading first.)
pub(crate) fn restore_at_end(seen: Seen) -> bool {
    seen == Seen::Off
}

/// What a restore, the turning on of alerts, came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fix {
    /// Nothing needed turning on.
    Untouched,
    /// Turned on and read back on.
    Restored,
    /// Not turned on, for the reason given; a restore is owed.
    Failed(String),
}

/// The sentences a call's answer gets: from the start check (`start`), and from the end
/// (`end`), which is the restore of a call that `turned_off` alerts or else the end check. The
/// same sentence is never given twice.
pub(crate) fn notes(start: &Fix, end: &Fix, turned_off: bool) -> Vec<String> {
    let mut out = Vec::new();
    push(&mut out, check_note(start));
    let last = if turned_off { off_note(end) } else { check_note(end) };
    push(&mut out, last);
    out
}

/// The text of a call refused because alerts could not be turned off for `reason`: the
/// refusal, the start check's sentence, and the clean-up restore's when it failed.
pub(crate) fn refusal(reason: &str, start: &Fix, cleanup: &Fix) -> Vec<String> {
    let mut out = vec![text::not_turned_off(reason)];
    push(&mut out, check_note(start));
    if let Fix::Failed(why) = cleanup {
        push(&mut out, Some(text::not_restored(why)));
    }
    out
}

/// The sentence of a check that found alerts off.
fn check_note(fix: &Fix) -> Option<String> {
    match fix {
        Fix::Untouched => None,
        Fix::Restored => Some(text::FOUND_OFF.to_owned()),
        Fix::Failed(why) => Some(text::not_restored(why)),
    }
}

/// The sentence of the restore that ends a call with alerts off.
fn off_note(fix: &Fix) -> Option<String> {
    match fix {
        Fix::Untouched => None,
        Fix::Restored => Some(text::OFF_FOR_CALL.to_owned()),
        Fix::Failed(why) => Some(text::not_restored(why)),
    }
}

/// Add `note` unless it is there already.
fn push(out: &mut Vec<String>, note: Option<String>) {
    if let Some(note) = note
        && !out.contains(&note)
    {
        out.push(note);
    }
}

#[cfg(test)]
mod tests;
