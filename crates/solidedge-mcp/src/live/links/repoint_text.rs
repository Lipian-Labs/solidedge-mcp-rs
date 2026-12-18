// SPDX-License-Identifier: MIT OR Apache-2.0
//! The text of `se_links_repoint`: a dry run's plan, a refusal, or the changes made (old ->
//! new as re-read afterwards) with the way back. Paths are shown in full, so they can be given
//! to the tool again as they are.

use std::fmt::Write as _;

use super::refusal;
use crate::backend::links::{
    ChangeDone, Planned, RepointDone, RepointOutcome, RepointSpec, quoted,
};
use crate::live::properties::plural;
use crate::live::{MAX_PATH_CHARS, safe_text};

/// One planned change as a row: `- "old" -> "new"`.
fn plan_line(plan: &Planned) -> String {
    format!("- {} -> {}\n", quoted(&plan.old), quoted(&plan.to))
}

/// The changes that would undo `done`, as `changes` for se_links_repoint.
fn way_back(done: &[ChangeDone]) -> String {
    let rows: Vec<String> = done
        .iter()
        .map(|d| {
            let now = d.now.as_deref().unwrap_or(&d.planned.to);
            format!("{{\"from\": {}, \"to\": {}}}", json_text(now), json_text(&d.planned.old))
        })
        .collect();
    format!("[{}]", rows.join(", "))
}

/// `text` as a JSON string (quotes, backslashes and controls escaped).
fn json_text(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The dry run's text.
fn dry_run(spec: &RepointSpec, planned: &[Planned]) -> String {
    let n = planned.len();
    let mut out = format!(
        "Dry run: nothing was written. In {}, {n} link{} would change:\n",
        quoted(&spec.file),
        plural(n)
    );
    for plan in planned {
        out.push_str(&plan_line(plan));
    }
    out.push_str(
        "Every new target exists and lies inside the folder. Call again with `apply: true` to \
         write. Each change is written into the file at once and cannot be undone by Solid \
         Edge; the answer then gives the changes that point the links back.\n",
    );
    out
}

/// The refusal's text: the reasons, then the file's links to choose from.
fn refused(reasons: &[String], links: &[Option<String>]) -> String {
    let mut out = refusal(reasons);
    if links.is_empty() {
        out.push_str("The file has no links.\n");
        return out;
    }
    let _ = writeln!(out, "The file's {} link{}:", links.len(), plural(links.len()));
    for link in links {
        match link {
            Some(name) => {
                let _ = writeln!(out, "- {}", quoted(name));
            }
            None => out.push_str("- (Design Manager did not return this link)\n"),
        }
    }
    out
}

/// The text after changes were sent: what changed, what failed, what was not sent, the way
/// back.
fn applied(
    spec: &RepointSpec,
    done: &[ChangeDone],
    rest: (Option<&(Planned, String)>, &[Planned]),
) -> String {
    let (failed, not_sent) = rest;
    let total =
        done.len().saturating_add(not_sent.len()).saturating_add(usize::from(failed.is_some()));
    let mut out = format!(
        "Changed {} of {total} link{} in {} (each re-read after the change):\n",
        done.len(),
        plural(total),
        quoted(&spec.file)
    );
    for change in done {
        let now = change.now.as_deref().unwrap_or(&change.planned.to);
        let _ = writeln!(out, "- {} -> {}", quoted(&change.planned.old), quoted(now));
    }
    if let Some((plan, why)) = failed {
        let _ = writeln!(
            out,
            "STOPPED at {} -> {}: {why}. This change may or may not have been written; \
             se_links shows the file's links as they are now.",
            quoted(&plan.old),
            quoted(&plan.to)
        );
    }
    if !not_sent.is_empty() {
        let _ = writeln!(out, "Not sent ({}):", not_sent.len());
        for plan in not_sent {
            out.push_str(&plan_line(plan));
        }
    }
    if !done.is_empty() {
        let _ = writeln!(
            out,
            "To go back, call se_links_repoint with the same `file` and `folder` and `changes`: \
             {} (an old target that no longer exists cannot be given back).",
            way_back(done)
        );
    }
    out
}

/// `se_links_repoint`'s text for `done`.
///
/// # Errors
///
/// The text of an error result when the changes were refused or one failed partway.
pub fn repoint_text(spec: &RepointSpec, done: &RepointDone) -> Result<String, String> {
    let mut text = match &done.outcome {
        RepointOutcome::Refused { reasons, links } => return Err(refused(reasons, links)),
        RepointOutcome::DryRun { planned } => dry_run(spec, planned),
        RepointOutcome::Applied { done: made, failed: None, not_sent } => {
            applied(spec, made, (None, not_sent))
        }
        RepointOutcome::Applied { done: made, failed: Some(failed), not_sent } => {
            let mut text = applied(spec, made, (Some(failed), not_sent));
            notes(&mut text, &done.notes);
            return Err(text);
        }
    };
    notes(&mut text, &done.notes);
    Ok(text)
}

/// The notes, one line each.
fn notes(out: &mut String, notes: &[String]) {
    for note in notes {
        let _ = writeln!(out, "Note: {}", safe_text(note, MAX_PATH_CHARS));
    }
}
