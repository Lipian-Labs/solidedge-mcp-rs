// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_links` (read-only, every mode) and `se_links_repoint` (`full` mode only): their
//! arguments, the path checks made before Design Manager is asked, and the text of the answers.
//! The tree's text is in [`tree_text`], the repoint's in [`repoint_text`].
//!
//! The user names the files by path, so the answers show paths: relative to `folder` (or to the
//! root file's folder) when a file lies inside it, in full when it lies outside.

use schemars::JsonSchema;
use serde::Deserialize;

use crate::backend::links::paths::{self, DiskFiles, Files, MAX_PATH_BYTES, RepointInput};
use crate::backend::links::{
    ChangeRequest, FILE_LIMIT, LinksRequest, MAX_CHANGES, MAX_DEPTH, MAX_WALK_TIME, RepointSpec,
    quoted,
};
use crate::backend::{Backend, BackendError};
use crate::live::same_file_name;

pub use self::repoint_text::repoint_text;
pub use self::tree_text::tree_text;

mod repoint_text;
mod tree_text;

/// Input of `se_links`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct LinksArgs {
    /// The file whose links to show: the absolute path of an .asm, .par, .psm, .dft or .pwd
    /// file.
    #[schemars(length(max = 2048))]
    pub file: String,
    /// How many levels to show: 1 (the default) is the file's own links only, at most 10.
    #[schemars(range(min = 1, max = 10))]
    pub depth: Option<u32>,
    /// An absolute folder: every link that leads outside it is marked. For a copied assembly,
    /// give the copy's folder.
    #[schemars(length(max = 2048))]
    pub folder: Option<String>,
    /// The most linked files to read (default 500, at most 2000).
    #[schemars(range(min = 1, max = 2000))]
    pub limit: Option<u32>,
}

/// One change of `se_links_repoint`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ChangeArg {
    /// The link to change, as se_links shows it: its full path (with "!member" for a member of
    /// a family), or its file name when no other link of the file has it.
    #[schemars(length(max = 2048))]
    pub from: String,
    /// The new target: the absolute path of an existing file inside `folder`, with the same
    /// extension as the old one.
    #[schemars(length(max = 2048))]
    pub to: String,
}

/// Input of `se_links_repoint`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct RepointArgs {
    /// The document whose links change: an absolute path inside `folder`.
    #[schemars(length(max = 2048))]
    pub file: String,
    /// An absolute folder (not a drive root, not on a network drive) that holds `file` and
    /// every new target.
    #[schemars(length(max = 2048))]
    pub folder: String,
    /// The changes, 1 to 200.
    #[schemars(length(min = 1, max = 200))]
    pub changes: Vec<ChangeArg>,
    /// true: write the changes. Default false: a dry run that reads, checks and lists what
    /// would change, and writes nothing.
    pub apply: Option<bool>,
}

/// The request `args` make, the paths checked and made canonical.
///
/// # Errors
///
/// The text of an error result for a path that is not absolute, does not exist or is not of
/// the right kind.
pub fn prepare_links(args: &LinksArgs, files: &dyn Files) -> Result<LinksRequest, String> {
    let file = paths::existing_file(files, "file", &args.file)?;
    let folder = match args.folder.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
        Some(text) => Some(paths::existing_folder(files, "folder", text)?),
        None => None,
    };
    let depth =
        args.depth.map_or(1, |d| usize::try_from(d).unwrap_or(MAX_DEPTH)).clamp(1, MAX_DEPTH);
    let linked = args
        .limit
        .map_or(FILE_LIMIT.0, |n| usize::try_from(n).unwrap_or(FILE_LIMIT.1))
        .clamp(1, FILE_LIMIT.1);
    Ok(LinksRequest {
        file,
        depth,
        folder,
        // The root file counts as one.
        max_files: linked.saturating_add(1),
        max_time: MAX_WALK_TIME,
    })
}

/// The changes of `args`, every path checked (see [`paths::check_repoint`]).
///
/// # Errors
///
/// The text of an error result listing every reason, when any change or path is refused.
pub fn prepare_repoint(args: &RepointArgs, files: &dyn Files) -> Result<RepointSpec, String> {
    check_changes(&args.changes).map_err(|reasons| refusal(&reasons))?;
    let targets: Vec<String> = args.changes.iter().map(|c| c.to.clone()).collect();
    let input = RepointInput { file: &args.file, folder: &args.folder, targets: &targets };
    let checked = paths::check_repoint(files, &input).map_err(|reasons| refusal(&reasons))?;
    let changes = args
        .changes
        .iter()
        .zip(checked.targets)
        .map(|(change, to)| ChangeRequest { from: change.from.trim().to_owned(), to })
        .collect();
    Ok(RepointSpec {
        file: checked.file,
        folder: checked.folder,
        changes,
        apply: args.apply.unwrap_or(false),
    })
}

/// The checks of `changes` that need no file system: 1 to [`MAX_CHANGES`], each `from` given
/// and not too long, no `from` twice.
fn check_changes(changes: &[ChangeArg]) -> Result<(), Vec<String>> {
    if changes.is_empty() {
        return Err(vec![format!(
            "Give `changes`: 1 to {MAX_CHANGES} of {{\"from\": the link as se_links shows it, \
             \"to\": the new target's absolute path}}."
        )]);
    }
    if changes.len() > MAX_CHANGES {
        return Err(vec![format!(
            "{} changes given; at most {MAX_CHANGES} per call.",
            changes.len()
        )]);
    }
    let mut reasons = Vec::new();
    for (at, change) in changes.iter().enumerate() {
        let from = change.from.trim();
        if from.is_empty() {
            reasons.push(format!("Change {} has no `from`.", at.saturating_add(1)));
        } else if from.len() > MAX_PATH_BYTES {
            reasons.push(format!(
                "The `from` of change {} is over the {MAX_PATH_BYTES}-byte limit.",
                at.saturating_add(1)
            ));
        } else if changes.iter().take(at).any(|c| same_file_name(c.from.trim(), from)) {
            let from = quoted(from);
            reasons.push(format!("{from} is given twice as `from`; give each link once."));
        }
    }
    if reasons.is_empty() { Ok(()) } else { Err(reasons) }
}

/// "Nothing was changed." and the reasons, one per line.
pub(crate) fn refusal(reasons: &[String]) -> String {
    let mut out = "Nothing was changed:\n".to_owned();
    for reason in reasons {
        out.push_str("- ");
        out.push_str(reason);
        out.push('\n');
    }
    out
}

/// `se_links`: check the paths, read the tree, render it. The inner `Err` is the text of an
/// error result.
///
/// # Errors
///
/// The backend's error.
pub fn answer(
    backend: &dyn Backend,
    args: &LinksArgs,
) -> Result<Result<String, String>, BackendError> {
    answer_with(backend, args, &DiskFiles)
}

/// [`answer`] with the file system `files`.
///
/// # Errors
///
/// As [`answer`].
pub fn answer_with(
    backend: &dyn Backend,
    args: &LinksArgs,
    files: &dyn Files,
) -> Result<Result<String, String>, BackendError> {
    let request = match prepare_links(args, files) {
        Ok(request) => request,
        Err(text) => return Ok(Err(text)),
    };
    let tree = backend.links(&request)?;
    Ok(tree_text(&tree, &request, crate::render::MAX_RESULT_CHARS))
}

/// `se_links_repoint`: check the paths, then plan (and with `apply`, make) the changes, and
/// render the outcome. The inner `Err` is the text of an error result.
///
/// # Errors
///
/// The backend's error.
pub fn repoint_answer(
    backend: &dyn Backend,
    args: &RepointArgs,
) -> Result<Result<String, String>, BackendError> {
    repoint_answer_with(backend, args, &DiskFiles)
}

/// [`repoint_answer`] with the file system `files`.
///
/// # Errors
///
/// As [`repoint_answer`].
pub fn repoint_answer_with(
    backend: &dyn Backend,
    args: &RepointArgs,
    files: &dyn Files,
) -> Result<Result<String, String>, BackendError> {
    let spec = match prepare_repoint(args, files) {
        Ok(spec) => spec,
        Err(text) => return Ok(Err(text)),
    };
    let done = backend.links_repoint(&spec)?;
    Ok(repoint_text(&spec, &done))
}

#[cfg(test)]
mod tests;
