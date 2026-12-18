// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp tool-members`: finds the index as `coverage` does, scans every manifest
//! against it and writes the report to stdout or to the file `--out` names. A manifest entry the
//! index does not have, or a member listed twice, fails the command with a line naming each.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::manifest::{TOOLS, ToolManifest};
use super::report::render;
use super::scan::scan;
use crate::cli::{EXIT_FAILURE, EXIT_OK, PROGRAM};
use crate::coverage::open_index;
use crate::output::Console;
use crate::paths::Env;

/// The options of `tool-members`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolMembersArgs {
    /// `--index`.
    pub index: Option<PathBuf>,
    /// `--out`: the file to write the report to instead of stdout.
    pub out: Option<PathBuf>,
    /// `--names`: also list the names of the missing members.
    pub names: bool,
}

fn fail<O: Write, E: Write>(console: &mut Console<O, E>, message: &str) -> u8 {
    console.err(&format!("{PROGRAM}: {message}"));
    EXIT_FAILURE
}

/// Writes `report` to stdout or to `out`; the exit code.
fn write_report<O: Write, E: Write>(
    console: &mut Console<O, E>,
    out: Option<&Path>,
    report: &str,
) -> u8 {
    let Some(file) = out else {
        return match console.try_out(report.trim_end()) {
            Ok(()) => EXIT_OK,
            Err(err) => fail(console, &format!("cannot write the report to stdout: {err}")),
        };
    };
    match std::fs::write(file, report) {
        Ok(()) => {
            console.err(&format!("wrote the tool members report to {}", file.display()));
            EXIT_OK
        }
        Err(err) => fail(console, &format!("cannot write {}: {err}", file.display())),
    }
}

/// Runs `tool-members` on every manifest of [`TOOLS`] and returns the exit code.
pub fn run<O: Write, E: Write>(
    args: &ToolMembersArgs,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    run_with(args, console, (env, TOOLS))
}

/// [`run`] on the manifests `tools`, with the index found through `env`.
pub fn run_with<O: Write, E: Write>(
    args: &ToolMembersArgs,
    console: &mut Console<O, E>,
    (env, tools): (&dyn Env, &[&ToolManifest]),
) -> u8 {
    let index = match open_index(args.index.as_deref(), env) {
        Ok(index) => index,
        Err(message) => return fail(console, &message),
    };
    let scanned = match scan(&index, tools) {
        Ok(scanned) => scanned,
        Err(err) => return fail(console, &format!("reading the index failed: {err}")),
    };
    let code = write_report(console, args.out.as_deref(), &render(&scanned, args.names));
    if code != EXIT_OK || scanned.problems.is_empty() {
        return code;
    }
    for problem in &scanned.problems {
        console.err(&format!("{PROGRAM}: {problem}"));
    }
    fail(
        console,
        &format!(
            "{} manifest entries do not match the index; fix the manifests under \
             src/tool_members/manifest",
            scanned.problems.len()
        ),
    )
}

#[cfg(test)]
mod tests;
