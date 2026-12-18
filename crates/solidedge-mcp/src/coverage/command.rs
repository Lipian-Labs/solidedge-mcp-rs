// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp coverage`: finds the index as `index stats` does, scans it and writes the
//! report to stdout or to the file `--out` names.

use std::io::Write;
use std::path::{Path, PathBuf};

use se_index::db::{DbError, Index};

use super::report::render;
use super::scan::scan;
use crate::cli::{EXIT_FAILURE, EXIT_OK, PROGRAM, build_command};
use crate::output::Console;
use crate::paths::{self, Env};

/// The options of `coverage`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageArgs {
    /// `--index`.
    pub index: Option<PathBuf>,
    /// `--out`: the file to write the report to instead of stdout.
    pub out: Option<PathBuf>,
}

fn fail<O: Write, E: Write>(console: &mut Console<O, E>, message: &str) -> u8 {
    console.err(&format!("{PROGRAM}: {message}"));
    EXIT_FAILURE
}

/// The index `--index`, `SE_MCP_INDEX` or the default names, opened; a message on failure.
pub(crate) fn open_index(flag: Option<&Path>, env: &dyn Env) -> Result<Index, String> {
    let (path, origin) = paths::index_path(flag, env).map_err(|e| e.to_string())?;
    Index::open(&path).map_err(|err| match err {
        DbError::Missing { .. } => format!(
            "no index at {}. Build it first: {}",
            path.display(),
            build_command(&path, origin)
        ),
        other => other.to_string(),
    })
}

/// Runs `coverage` and returns the exit code.
pub fn run<O: Write, E: Write>(
    args: &CoverageArgs,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let index = match open_index(args.index.as_deref(), env) {
        Ok(index) => index,
        Err(message) => return fail(console, &message),
    };
    let report = match scan(&index) {
        Ok(tally) => render(&tally),
        Err(err) => return fail(console, &format!("reading the index failed: {err}")),
    };
    let Some(file) = &args.out else {
        return match console.try_out(report.trim_end()) {
            Ok(()) => EXIT_OK,
            Err(err) => fail(console, &format!("cannot write the report to stdout: {err}")),
        };
    };
    match std::fs::write(file, report) {
        Ok(()) => {
            console.err(&format!("wrote the coverage report to {}", file.display()));
            EXIT_OK
        }
        Err(err) => fail(console, &format!("cannot write {}: {err}", file.display())),
    }
}

#[cfg(test)]
mod tests;
