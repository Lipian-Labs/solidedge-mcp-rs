// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp`: parse the command line, run it, map the outcome to an exit code (0 ok,
//! 1 runtime failure, 2 usage error). See the library crate for everything else.
#![forbid(unsafe_code)]

use std::process::ExitCode;

use solidedge_mcp::cli;
use solidedge_mcp::output::Console;
use solidedge_mcp::paths::ProcessEnv;

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect();
    ExitCode::from(cli::run(args, &ProcessEnv, &mut Console::std()))
}
