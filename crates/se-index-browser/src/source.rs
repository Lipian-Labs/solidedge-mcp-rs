// SPDX-License-Identifier: MIT OR Apache-2.0
//! Finding and opening the index file, and the words shown when there is none.
//!
//! The file is found by the server's rule (`index_path` in `crates/solidedge-mcp/src/paths.rs`):
//! `--index`, else `SE_MCP_INDEX`, else `index.db` in `%LOCALAPPDATA%\solidedge-mcp-rs`; a
//! variable set to an empty string counts as unset. The rule is repeated here, not imported:
//! this crate is built apart from the server (see `README.md`). Keep the two in step.
//!
//! The index is opened read-only by `se-index`; this program never writes to it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use se_index::db::{DbError, Index};

/// Names the index file, overriding the per-user default. The server's `INDEX_ENV`.
pub const INDEX_ENV: &str = "SE_MCP_INDEX";
/// Names the per-user data folder's parent.
const LOCAL_DATA_ENV: &str = "LOCALAPPDATA";
/// The folder under the per-user data folder that holds the index. The server's `DATA_DIR_NAME`.
const DATA_DIR_NAME: &str = "solidedge-mcp-rs";
/// The index file name. The server's `INDEX_FILE_NAME`.
const INDEX_FILE_NAME: &str = "index.db";
/// The command that builds the index, named in every message about a missing or stale one.
pub const BUILD_COMMAND: &str = "solidedge-mcp index build";

/// The command that builds the index at `path`: with `--index` when the browser was given the
/// file by `--index`, so the build writes the file the browser opens; the plain command reads
/// `SE_MCP_INDEX` and the per-user default itself.
#[must_use]
pub fn build_command(path: &Path, from_flag: bool) -> String {
    if from_flag {
        format!("{BUILD_COMMAND} --index \"{}\"", path.display())
    } else {
        BUILD_COMMAND.to_owned()
    }
}

/// The index file to open: `flag` (the value of `--index`), else `SE_MCP_INDEX`, else the
/// per-user default. `var` reads an environment variable.
///
/// # Errors
///
/// The message to show when nothing names the index and `LOCALAPPDATA` is unset.
pub fn index_path(
    flag: Option<&Path>,
    var: impl Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, String> {
    let non_empty = |key: &str| var(key).filter(|value| !value.is_empty());
    if let Some(path) = flag {
        return Ok(path.to_path_buf());
    }
    if let Some(path) = non_empty(INDEX_ENV) {
        return Ok(PathBuf::from(path));
    }
    non_empty(LOCAL_DATA_ENV)
        .map(|base| PathBuf::from(base).join(DATA_DIR_NAME).join(INDEX_FILE_NAME))
        .ok_or_else(|| {
            format!(
                "Cannot tell where the index is: {LOCAL_DATA_ENV} is not set.\n\nPass --index \
                 <file> or set {INDEX_ENV}."
            )
        })
}

/// Open the index the server would use, given the value of `--index`.
///
/// # Errors
///
/// The message to show in the window: where the index was looked for and what to do.
pub fn open(flag: Option<&Path>, var: impl Fn(&str) -> Option<OsString>) -> Result<Index, String> {
    let path = index_path(flag, var)?;
    Index::open(&path).map_err(|err| explain(&path, flag.is_some(), &err))
}

/// Why the index at `path` cannot be shown, and what to do about it; `from_flag` says that
/// `--index` named the file.
#[must_use]
pub fn explain(path: &Path, from_flag: bool, error: &DbError) -> String {
    let build = build_command(path, from_flag);
    let path = path.display();
    let elsewhere = format!("To open another file, pass --index <file> or set {INDEX_ENV}.");
    match error {
        DbError::Missing { .. } => format!(
            "There is no index at {path}.\n\nBuild it with `{build}`, then start the \
             browser again. {elsewhere}"
        ),
        DbError::SchemaMismatch { .. } => format!(
            "The index at {path} was built by another version of the tools.\n\nRebuild it with \
             `{build}`. {elsewhere}"
        ),
        DbError::NotAnIndex { .. } => format!(
            "{path} is not a Solid Edge API index.\n\nBuild one with `{build}`. \
             {elsewhere}"
        ),
        other => format!("The index at {path} cannot be read: {other}.\n\n{elsewhere}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::scratch::Scratch;

    /// An environment of fixed variables.
    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |key| vars.iter().find(|(k, _)| *k == key).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn the_flag_beats_the_variable_beats_the_default() {
        let vars = [("SE_MCP_INDEX", "/env/index.db"), ("LOCALAPPDATA", "/local")];
        let flag = PathBuf::from("/flag/index.db");
        assert_eq!(index_path(Some(&flag), env(&vars)), Ok(flag));
        assert_eq!(index_path(None, env(&vars)), Ok(PathBuf::from("/env/index.db")));
        // An empty variable counts as unset.
        let vars = [("SE_MCP_INDEX", ""), ("LOCALAPPDATA", "/local")];
        assert_eq!(
            index_path(None, env(&vars)),
            Ok(PathBuf::from("/local").join("solidedge-mcp-rs").join("index.db"))
        );
    }

    #[test]
    fn no_data_folder_and_no_name_is_reported() {
        for vars in [&[][..], &[("LOCALAPPDATA", "")]] {
            let message = index_path(None, env(vars)).unwrap_err();
            assert!(message.contains("--index <file>"), "{message}");
            assert!(message.contains("SE_MCP_INDEX"), "{message}");
        }
    }

    #[test]
    fn a_missing_index_names_the_file_and_the_build_command() {
        let scratch = Scratch::new("missing");
        let path = scratch.path().join("index.db");
        let message = open(Some(&path), env(&[])).unwrap_err();
        assert!(message.contains(&path.display().to_string()), "{message}");
        let build = format!("solidedge-mcp index build --index \"{}\"", path.display());
        assert!(message.contains(&build), "{message}");
        assert!(message.contains("--index <file>"), "{message}");
        assert!(message.contains("SE_MCP_INDEX"), "{message}");
    }

    #[test]
    fn the_build_command_names_the_file_only_when_the_flag_did() {
        let path = Path::new("custom.db");
        assert_eq!(build_command(path, true), "solidedge-mcp index build --index \"custom.db\"");
        assert_eq!(build_command(path, false), "solidedge-mcp index build");
        let vars = [("SE_MCP_INDEX", "missing-by-variable.db")];
        let message = open(None, env(&vars)).unwrap_err();
        assert!(message.contains("`solidedge-mcp index build`"), "{message}");
    }

    #[test]
    fn a_file_that_is_not_an_index_is_said_to_be_none() {
        let scratch = Scratch::new("other");
        let path = scratch.path().join("notes.db");
        fs::write(&path, "not a database").unwrap();
        let message = open(Some(&path), env(&[])).unwrap_err();
        assert!(message.contains("is not a Solid Edge API index"), "{message}");
        assert!(message.contains("solidedge-mcp index build"), "{message}");
    }
}
