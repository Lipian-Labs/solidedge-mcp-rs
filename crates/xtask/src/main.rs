// SPDX-License-Identifier: MIT OR Apache-2.0
//! `cargo xtask <command>`: development commands for this repository, run from any folder of its
//! workspace (not from inside `crates/se-index-browser`, a workspace of its own).
//!
//! - `browser [arguments]`: build and open the index browser (`crates/se-index-browser`, a
//!   workspace of its own) with its arguments passed on, e.g. `--index <file>`.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The usage text.
const USAGE: &str = "\
Usage:
  cargo xtask browser [--index <file>]   Build and open the index browser.
  cargo xtask help                       Show this text.";
/// The index browser's manifest, from the repository's root.
const BROWSER_MANIFEST: &str = "crates/se-index-browser/Cargo.toml";
/// How many folders this crate's manifest is below the repository's root (`crates/xtask`).
const DEPTH_BELOW_ROOT: usize = 2;
/// Exit code: a usage error.
const EXIT_USAGE: u8 = 2;
/// Exit code: the command could not be run or failed.
const EXIT_FAILURE: u8 = 1;

/// Writes `message` to stderr; a failed write is dropped, there is nowhere left to report it.
fn say(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}

/// The repository's root: the folder that holds `crates/xtask`.
fn root() -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(DEPTH_BELOW_ROOT).map(Path::to_path_buf)
}

/// The exit code of a finished command: its own when it fits, else failure.
fn code_of(status: std::process::ExitStatus) -> ExitCode {
    if status.success() {
        return ExitCode::SUCCESS;
    }
    let code = status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(EXIT_FAILURE);
    ExitCode::from(code)
}

/// Build and run the index browser with `arguments`, using the cargo that runs this command.
fn browser(arguments: Vec<OsString>) -> ExitCode {
    let Some(root) = root() else {
        say("xtask: cannot find the repository's root from this crate's folder");
        return ExitCode::from(EXIT_FAILURE);
    };
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let manifest = root.join(BROWSER_MANIFEST);
    let status = Command::new(cargo)
        .arg("run")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--")
        .args(arguments)
        .status();
    match status {
        Ok(status) => code_of(status),
        Err(err) => {
            say(&format!("xtask: cannot run cargo for {}: {err}", manifest.display()));
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let command = arguments.next();
    match command.as_deref().and_then(|c| c.to_str()) {
        Some("browser") => browser(arguments.collect()),
        Some("help" | "-h" | "--help") => {
            say(USAGE);
            ExitCode::SUCCESS
        }
        Some(other) => {
            say(&format!("xtask: unknown command '{other}'\n{USAGE}"));
            ExitCode::from(EXIT_USAGE)
        }
        None => {
            say(USAGE);
            ExitCode::from(EXIT_USAGE)
        }
    }
}
