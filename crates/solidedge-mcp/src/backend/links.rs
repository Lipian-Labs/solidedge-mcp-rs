// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_links` and `se_links_repoint`: the links between Solid Edge files on
//! disk, read and changed through Design Manager without opening the models in Solid Edge, as
//! [`Backend::links`](super::Backend::links) and
//! [`Backend::links_repoint`](super::Backend::links_repoint) take and return them. The COM side
//! is `com/links.rs`.
//!
//! This module also holds the pure rules of a repoint: how a `from` names a link and which
//! changes are refused before anything is written ([`plan_changes`]). The path rules (absolute,
//! canonical, inside a folder, not on a network drive) are in [`paths`], the bounded walk of the
//! link tree in [`tree`].
//!
//! # What Design Manager answers (measured with Solid Edge 2026)
//!
//! A link's `FullName` is the linked file's full path, followed by `!member` for a member of a
//! family of parts or assemblies (`C:\x\a.par!Member1`); the file is the part before `!`. Its
//! `Status` is 0 when the file is there and 6 when it is not found at the link; other numbers
//! are shown as they are. Solid Edge resolves a link next to the parent file first, then at the
//! stored full path, so a copied assembly whose links still lead to the original's folder opens
//! the ORIGINALS unless a file of the same name lies next to it.

use std::time::Duration;

use crate::live::{MAX_PATH_CHARS, safe_text, same_file_name};

pub mod paths;
pub mod tree;

/// The deepest `depth` `se_links` takes.
pub const MAX_DEPTH: usize = 10;
/// The most files one `se_links` walk reads, and the default.
pub const FILE_LIMIT: (usize, usize) = (500, 2000);
/// The longest one walk may take; it stops there and says so.
pub const MAX_WALK_TIME: Duration = Duration::from_secs(120);
/// The most changes one `se_links_repoint` call takes.
pub const MAX_CHANGES: usize = 200;
/// `Status` of a link whose file is there.
pub const STATUS_OK: i64 = 0;
/// `Status` of a link whose file is not found (also after the target was deleted).
pub const STATUS_NOT_FOUND: i64 = 6;
/// The file types that hold links, by extension (lower case, without the dot).
pub const LINKED_KINDS: [&str; 5] = ["asm", "par", "psm", "dft", "pwd"];

/// What [`Backend::links`](super::Backend::links) reads. Paths are canonical, without the
/// `\\?\` prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinksRequest {
    /// The file whose links are read.
    pub file: String,
    /// How many levels: 1 is the file's direct links only.
    pub depth: usize,
    /// Links that lead outside this folder are marked.
    pub folder: Option<String>,
    /// The most distinct files to read, the root file included.
    pub max_files: usize,
    /// The longest the walk may take.
    pub max_time: Duration,
}

/// One link of the tree. `None` fields are unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkInfo {
    /// Its place: 1-based positions under its parents; its length is its level.
    pub path: Vec<usize>,
    /// Whether Design Manager returned it at all; when not, every other field is empty.
    pub read: bool,
    /// The link as Design Manager gives it (`FullName`), a member name included.
    pub full_name: Option<String>,
    /// Its `Status`.
    pub status: Option<i64>,
    /// Whether its file is on disk, checked apart from Design Manager.
    pub on_disk: Option<bool>,
    /// Whether its path is on neither a drive letter nor the root file's own server: its file is not looked
    /// up and its links are not read (a file must not choose which servers are contacted).
    pub other_server: bool,
    /// A file of the same name next to the parent file, which Solid Edge opens instead.
    pub opens_instead: Option<String>,
    /// Whether the file it opens lies outside the request's folder.
    pub outside: bool,
    /// Whether its file was already shown higher up (it is not walked again).
    pub shown_above: bool,
    /// How many links of its own it has, when they were counted.
    pub links: Option<usize>,
}

/// Why a walk stopped before its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkStop {
    /// It read this many files ([`LinksRequest::max_files`]).
    Files(usize),
    /// It ran this long ([`LinksRequest::max_time`]).
    Time(Duration),
}

/// What one walk cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WalkStats {
    /// Distinct files read, the root file included.
    pub files: usize,
    /// Gets and method calls made to Design Manager.
    pub calls: usize,
    /// How long it took, starting Design Manager included.
    pub elapsed: Duration,
}

/// The link tree of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkTree {
    /// The file, as asked.
    pub root: String,
    /// Its `Status` as Design Manager opened it (6 also for a file that is not a model).
    pub root_status: Option<i64>,
    /// How many direct links it has, when they were counted.
    pub root_links: Option<usize>,
    /// The links, in depth-first order.
    pub items: Vec<LinkInfo>,
    /// Why the walk stopped early, if it did.
    pub stop: Option<WalkStop>,
    /// What it cost.
    pub stats: WalkStats,
    /// Things to tell that are not links (a close or a restore that failed).
    pub notes: Vec<String>,
}

/// One change as `se_links_repoint` takes it, after its paths were checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRequest {
    /// The link as `se_links` shows it: a full path, or a unique file name.
    pub from: String,
    /// The new target: a canonical full path, with `!member` when given.
    pub to: String,
}

/// What [`Backend::links_repoint`](super::Backend::links_repoint) does. Paths are canonical and
/// checked (see [`paths`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepointSpec {
    /// The document whose links change.
    pub file: String,
    /// The folder `file` and every new target lie in.
    pub folder: String,
    /// The changes, in order.
    pub changes: Vec<ChangeRequest>,
    /// Whether to write; without it nothing is written.
    pub apply: bool,
}

/// One change matched to its link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// The link's position among the document's direct links, 0-based, when planned.
    pub index: usize,
    /// The link as Design Manager gave it before the change.
    pub old: String,
    /// The new target.
    pub to: String,
}

/// One change that was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeDone {
    /// The change.
    pub planned: Planned,
    /// The link as re-read afterwards, when it was found.
    pub now: Option<String>,
}

/// What `se_links_repoint` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepointOutcome {
    /// Nothing was written: the changes do not fit the document's links.
    Refused {
        /// Every reason, one sentence each.
        reasons: Vec<String>,
        /// The document's direct links, as Design Manager gave them.
        links: Vec<Option<String>>,
    },
    /// A dry run: nothing was written; these changes would be made.
    DryRun {
        /// The changes.
        planned: Vec<Planned>,
    },
    /// The changes were sent, in order, until one failed.
    Applied {
        /// The changes made, each re-read and found as asked.
        done: Vec<ChangeDone>,
        /// The change that failed, with what was found after it, when one did.
        failed: Option<(Planned, String)>,
        /// The changes not sent.
        not_sent: Vec<Planned>,
    },
}

/// What `se_links_repoint` did, and what else there is to tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepointDone {
    /// The outcome.
    pub outcome: RepointOutcome,
    /// Things to tell besides (a restore that failed).
    pub notes: Vec<String>,
}

/// `C:\x\a.par!Member1` as (`C:\x\a.par`, `Some("Member1")`). The member mark is the first `!`
/// in the last path part that follows a known extension ([`LINKED_KINDS`]), so a `!` in a
/// folder or file name is not taken for one.
#[must_use]
pub fn split_member(full: &str) -> (&str, Option<&str>) {
    let start = full.rfind(['\\', '/']).map_or(0, |at| at.saturating_add(1));
    let last = full.get(start..).unwrap_or("");
    for (at, _) in last.match_indices('!') {
        let Some(file) = full.get(..start.saturating_add(at)) else { continue };
        if extension(file).is_some_and(|e| LINKED_KINDS.contains(&e.as_str())) {
            let member = full.get(start.saturating_add(at).saturating_add(1)..).unwrap_or("");
            return (file, Some(member));
        }
    }
    (full, None)
}

/// The extension of the last path part of `path`, lower case, without the dot.
#[must_use]
pub fn extension(path: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        return None;
    }
    Some(ext.to_lowercase())
}

/// The last path part of `path`.
#[must_use]
pub fn last_part(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Which of `links` `from` names: a full name compared whole (ignoring case), then a full
/// path compared with each link's file; without a separator, a file name compared with each
/// link's last part, then with its file's name. The first rule that matches anything decides.
#[must_use]
pub fn match_link(from: &str, links: &[Option<String>]) -> Vec<usize> {
    let from = from.trim();
    let by_path = from.contains(['\\', '/']);
    let names = |full: &str, whole: bool| {
        let target = if whole { full } else { split_member(full).0 };
        if by_path { same_file_name(target, from) } else { same_file_name(last_part(target), from) }
    };
    for whole in [true, false] {
        let found: Vec<usize> = links
            .iter()
            .enumerate()
            .filter(|(_, link)| link.as_deref().is_some_and(|full| names(full, whole)))
            .map(|(at, _)| at)
            .collect();
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// The `changes` matched to `links` (the direct links of `file`), or every reason to refuse
/// them all: a `from` that names no link or several (with the candidates), two changes of one
/// link, a new target whose extension differs from the old one's (a part may not become a sheet
/// metal part either), a new target that is `file` itself or the link's present target, and
/// a new target that is the old target of another change (a chain or a swap).
///
/// # Errors
///
/// The reasons, one sentence each, when any change is refused; then nothing may be written.
pub fn plan_changes(
    file: &str,
    links: &[Option<String>],
    changes: &[ChangeRequest],
) -> Result<Vec<Planned>, Vec<String>> {
    let mut reasons = Vec::new();
    let mut planned: Vec<Planned> = Vec::new();
    for change in changes {
        match plan_one(file, links, change) {
            Ok(plan) => {
                if planned.iter().any(|p| p.index == plan.index) {
                    reasons.push(format!(
                        "Two changes name the link {}; give each link once.",
                        quoted(&plan.old)
                    ));
                } else {
                    planned.push(plan);
                }
            }
            Err(reason) => reasons.push(reason),
        }
    }
    for plan in &planned {
        if planned.iter().any(|other| same_file_name(&other.to, &plan.old)) {
            reasons.push(format!(
                "One change leads to {}, which another change moves away from; chains and swaps \
                 are not done in one call. Make one of them first.",
                quoted(&plan.old)
            ));
        }
    }
    if reasons.is_empty() { Ok(planned) } else { Err(reasons) }
}

/// One change matched and checked.
fn plan_one(
    file: &str,
    links: &[Option<String>],
    change: &ChangeRequest,
) -> Result<Planned, String> {
    let found = match_link(&change.from, links);
    let (from, to) = (quoted(&change.from), quoted(&change.to));
    let index = match found.as_slice() {
        [one] => *one,
        [] => return Err(format!("{from} names none of the file's links.")),
        many => {
            let names: Vec<String> =
                many.iter().filter_map(|at| links.get(*at)?.as_deref()).map(quoted).collect();
            return Err(format!(
                "{from} names {} links; give one of their full names: {}.",
                many.len(),
                names.join(", ")
            ));
        }
    };
    let old = links.get(index).cloned().flatten().unwrap_or_default();
    let (old_file, _) = split_member(&old);
    let (to_file, _) = split_member(&change.to);
    if extension(old_file) != extension(to_file) {
        let kind =
            extension(old_file).map_or_else(|| "no extension".to_owned(), |e| format!(".{e}"));
        return Err(format!(
            "{to} has another extension than the link {} ({kind}); a link keeps its type of file.",
            quoted(&old)
        ));
    }
    if same_file_name(to_file, file) {
        return Err(format!("{to} is the file itself; a file cannot link to itself."));
    }
    if same_file_name(&change.to, &old) {
        return Err(format!("The link {} already leads to {to}.", quoted(&old)));
    }
    Ok(Planned { index, old, to: change.to.clone() })
}

/// `text` made safe, in double quotes.
pub(crate) fn quoted(text: &str) -> String {
    format!("\"{}\"", safe_text(text, MAX_PATH_CHARS))
}

/// How many of `links` are `target` (whole full names, ignoring case).
#[must_use]
pub fn count_of(links: &[Option<String>], target: &str) -> usize {
    links.iter().filter(|l| l.as_deref().is_some_and(|l| same_file_name(l, target))).count()
}

#[cfg(test)]
mod tests;
