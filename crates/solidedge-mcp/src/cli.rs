// SPDX-License-Identifier: MIT OR Apache-2.0
//! The command line: `index build`, `index stats` and `serve`.
//!
//! The parser is written by hand: three commands and six options do not need an argument-parsing
//! crate, and keeping it here keeps every byte of console output under [`crate::output`].
//! Usage errors exit with code 2, runtime failures with 1.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use se_index::db::{DbError, Index};

use crate::index_build::{self, BuildPlan, SignatureSource};
use crate::output::Console;
use crate::paths::{self, Env, Origin};

/// Exit code: success.
pub const EXIT_OK: u8 = 0;
/// Exit code: the command ran and failed.
pub const EXIT_FAILURE: u8 = 1;
/// Exit code: the command line was wrong.
pub const EXIT_USAGE: u8 = 2;

/// The program name used in messages.
pub const PROGRAM: &str = "solidedge-mcp";

/// The help text.
pub const USAGE: &str = "\
solidedge-mcp: MCP server (stdio) for the Solid Edge automation API

Usage:
  solidedge-mcp index build [--install <folder>] [--sdk <folder>] [--index <file>] [--quiet]
  solidedge-mcp index build --idl <folder> [--sdk <folder>] [--index <file>] [--quiet]
  solidedge-mcp index stats [--index <file>]
  solidedge-mcp serve [--index <file>]
  solidedge-mcp --help | --version

Commands:
  index build   Build the API index from the type libraries of the Solid Edge installation
                (Windows), optionally enriched with an extracted SDK help folder.
  index stats   Show what the index holds.
  serve         Run the MCP server on stdin/stdout (started by an MCP client).

Options:
  --install <folder>  The Solid Edge installation or its Program folder
                      (default: SE_MCP_INSTALL, else the registry).
  --sdk <folder>      An extracted help folder (.html pages and the .hhc contents file, or a
                      folder whose chm_extract child holds them); API_Samples/Samples next to it
                      is read too (default: SE_MCP_SDK, else none).
  --idl <folder>      Developer option: read signatures from the *.idl files in a folder instead
                      of the type libraries. Works on every platform.
  --index <file>      The index file (default: SE_MCP_INDEX, else the per-user data folder).
  --quiet, -q         No progress on stderr.
";

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Print the help text.
    Help,
    /// Print the version.
    Version,
    /// `index build`.
    Build(BuildArgs),
    /// `index stats`.
    Stats {
        /// `--index`.
        index: Option<PathBuf>,
    },
    /// `serve`.
    Serve {
        /// `--index`.
        index: Option<PathBuf>,
    },
}

/// The options of `index build`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildArgs {
    /// `--install`.
    pub install: Option<PathBuf>,
    /// `--sdk`.
    pub sdk: Option<PathBuf>,
    /// `--idl`.
    pub idl: Option<PathBuf>,
    /// `--index`.
    pub index: Option<PathBuf>,
    /// `--quiet`.
    pub quiet: bool,
}

/// A command line that cannot be understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(pub String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

fn usage(message: impl Into<String>) -> UsageError {
    UsageError(message.into())
}

/// One option value, or a flag.
struct Options {
    args: std::vec::IntoIter<OsString>,
}

impl Options {
    /// The next `(name, inline value)` pair, `None` at the end.
    fn next(&mut self) -> Option<Result<(String, Option<OsString>), UsageError>> {
        let arg = self.args.next()?;
        let Some(text) = arg.to_str() else {
            return Some(Err(usage(format!("unexpected argument {}", arg.display()))));
        };
        if !text.starts_with('-') {
            return Some(Err(usage(format!("unexpected argument '{text}'"))));
        }
        Some(Ok(match text.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                (name.to_owned(), Some(OsString::from(value)))
            }
            _ => (text.to_owned(), None),
        }))
    }

    /// The value of option `name`: inline (`--name=value`) or the next argument.
    fn value(&mut self, name: &str, inline: Option<OsString>) -> Result<PathBuf, UsageError> {
        let value = match inline {
            Some(v) => v,
            None => self.args.next().ok_or_else(|| usage(format!("{name} needs a value")))?,
        };
        if value.is_empty() || value.to_str().is_some_and(|v| v.starts_with("--")) {
            return Err(usage(format!("{name} needs a value")));
        }
        Ok(PathBuf::from(value))
    }
}

fn set_once(slot: &mut Option<PathBuf>, name: &str, value: PathBuf) -> Result<(), UsageError> {
    if slot.is_some() {
        return Err(usage(format!("{name} given twice")));
    }
    *slot = Some(value);
    Ok(())
}

/// Parse the arguments after the program name.
///
/// # Errors
///
/// [`UsageError`] for a missing or unknown command, an unknown option, a missing value, an
/// option given twice, or `--idl` together with `--install`.
pub fn parse(args: Vec<OsString>) -> Result<Command, UsageError> {
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        return Err(usage("missing command"));
    };
    let first = first.to_str().map(str::to_owned).unwrap_or_default();
    let command = match first.as_str() {
        "-h" | "--help" | "help" => return Ok(Command::Help),
        "-V" | "--version" => return Ok(Command::Version),
        "index" => match args.next().as_deref().and_then(OsStr::to_str) {
            Some("build") => "build",
            Some("stats") => "stats",
            Some("-h" | "--help") => return Ok(Command::Help),
            Some(other) => return Err(usage(format!("unknown index command '{other}'"))),
            None => return Err(usage("missing index command: build or stats")),
        },
        "serve" => "serve",
        other => return Err(usage(format!("unknown command '{other}'"))),
    };
    let mut options = Options { args: args.collect::<Vec<_>>().into_iter() };
    let mut build = BuildArgs::default();
    while let Some(next) = options.next() {
        let (name, inline) = next?;
        let takes_value = matches!(name.as_str(), "--index" | "--install" | "--sdk" | "--idl");
        if !takes_value && inline.is_some() {
            return Err(usage(format!("{name} takes no value")));
        }
        match (command, name.as_str()) {
            (_, "-h" | "--help") => return Ok(Command::Help),
            (_, "--index") => set_once(&mut build.index, &name, options.value(&name, inline)?)?,
            ("build", "--install") => {
                set_once(&mut build.install, &name, options.value(&name, inline)?)?;
            }
            ("build", "--sdk") => set_once(&mut build.sdk, &name, options.value(&name, inline)?)?,
            ("build", "--idl") => set_once(&mut build.idl, &name, options.value(&name, inline)?)?,
            ("build", "--quiet" | "-q") => {
                if build.quiet {
                    return Err(usage(format!("{name} given twice")));
                }
                build.quiet = true;
            }
            _ => return Err(usage(format!("unknown option '{name}' for {command}"))),
        }
    }
    match command {
        "build" => {
            if build.idl.is_some() && build.install.is_some() {
                return Err(usage("--idl and --install cannot be used together"));
            }
            Ok(Command::Build(build))
        }
        "stats" => Ok(Command::Stats { index: build.index }),
        _ => Ok(Command::Serve { index: build.index }),
    }
}

/// Parse and run one command line. Returns the exit code.
pub fn run<O: Write, E: Write>(
    args: Vec<OsString>,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let command = match parse(args) {
        Ok(command) => command,
        Err(err) => {
            console.err(&format!("{PROGRAM}: {err}"));
            console.err(&format!("Run '{PROGRAM} --help' for usage."));
            return EXIT_USAGE;
        }
    };
    let code = match command {
        Command::Help => {
            console.out(USAGE.trim_end());
            EXIT_OK
        }
        Command::Version => {
            console.out(&format!("{PROGRAM} {}", env!("CARGO_PKG_VERSION")));
            EXIT_OK
        }
        Command::Build(args) => run_build(&args, env, console),
        Command::Stats { index } => run_stats(index, env, console),
        Command::Serve { index } => run_serve(index, env, console),
    };
    console.flush();
    code
}

fn fail<O: Write, E: Write>(console: &mut Console<O, E>, message: &str) -> u8 {
    console.err(&format!("{PROGRAM}: {message}"));
    EXIT_FAILURE
}

/// The command that builds the index the user is pointing at, for messages.
#[must_use]
pub fn build_command(index: &std::path::Path, origin: Origin) -> String {
    match origin {
        Origin::Flag => format!("{PROGRAM} index build --index \"{}\"", index.display()),
        Origin::Env => format!("{PROGRAM} index build (with {} set as now)", paths::INDEX_ENV),
        Origin::Default => format!("{PROGRAM} index build"),
    }
}

fn run_build<O: Write, E: Write>(
    args: &BuildArgs,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let plan = match plan_build(args, env) {
        Ok(plan) => plan,
        Err(message) => return fail(console, &message),
    };
    let quiet = args.quiet;
    let mut progress = |line: &str| {
        if !quiet {
            console.err(line);
        }
    };
    let result = index_build::build(&plan, &mut progress);
    match result {
        Ok(summary) => {
            for line in index_build::report_lines(&summary) {
                console.out(&line);
            }
            EXIT_OK
        }
        Err(err) => {
            let code = fail(console, &err.to_string());
            console.err("The existing index, if any, was left unchanged.");
            code
        }
    }
}

/// Resolve every source of a build; a message for the user on failure.
fn plan_build(args: &BuildArgs, env: &dyn Env) -> Result<BuildPlan, String> {
    let (index, _) = paths::index_path(args.index.as_deref(), env).map_err(|e| e.to_string())?;
    let signatures = match &args.idl {
        Some(dir) => SignatureSource::Idl { dir: dir.clone() },
        None => {
            let program = match paths::named_install(args.install.as_deref(), env) {
                Some((path, _)) => paths::program_dir(&path).map_err(|e| e.to_string())?,
                None => {
                    registry_install().ok_or_else(|| paths::PathError::NoInstall.to_string())?
                }
            };
            SignatureSource::TypeLibraries { program }
        }
    };
    let help = match paths::named_sdk(args.sdk.as_deref(), env) {
        Some((path, _)) => Some(paths::find_help(&path).map_err(|e| e.to_string())?),
        None => None,
    };
    Ok(BuildPlan { index, signatures, help })
}

/// The installation the registry knows (Windows only).
#[cfg(windows)]
fn registry_install() -> Option<PathBuf> {
    // `find_install_dir` reads SE_MCP_INSTALL first; it was found unset or empty above, and an
    // empty value makes it fall through to the registry as well.
    se_com::typelib::find_install_dir()
}

/// There is no registry outside Windows; type libraries cannot be read there anyway.
#[cfg(not(windows))]
fn registry_install() -> Option<PathBuf> {
    None
}

fn run_stats<O: Write, E: Write>(
    index: Option<PathBuf>,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let (path, origin) = match paths::index_path(index.as_deref(), env) {
        Ok(found) => found,
        Err(err) => return fail(console, &err.to_string()),
    };
    let opened = Index::open(&path).and_then(|index| index.stats());
    let stats = match opened {
        Ok(stats) => stats,
        Err(DbError::Missing { .. }) => {
            return fail(
                console,
                &format!(
                    "no index at {}. Build it first: {}",
                    path.display(),
                    build_command(&path, origin)
                ),
            );
        }
        Err(err) => return fail(console, &err.to_string()),
    };
    let size = std::fs::metadata(&path).map_or(0, |m| m.len());
    for line in index_build::stats_lines(&path, size, &stats) {
        console.out(&line);
    }
    EXIT_OK
}

fn run_serve<O: Write, E: Write>(
    index: Option<PathBuf>,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let (path, origin) = match paths::index_path(index.as_deref(), env) {
        Ok(found) => found,
        Err(err) => return fail(console, &err.to_string()),
    };
    match crate::server::serve_stdio(path.clone(), build_command(&path, origin)) {
        Ok(()) => EXIT_OK,
        Err(err) => fail(console, &err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn err(list: &[&str]) -> String {
        parse(args(list)).unwrap_err().0
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse(args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(args(&["help"])), Ok(Command::Help));
        assert_eq!(parse(args(&["-V"])), Ok(Command::Version));
        assert_eq!(parse(args(&["index", "--help"])), Ok(Command::Help));
        assert_eq!(parse(args(&["serve", "--help"])), Ok(Command::Help));
        assert_eq!(parse(args(&["serve"])), Ok(Command::Serve { index: None }));
        assert_eq!(
            parse(args(&["serve", "--index", "a.db"])),
            Ok(Command::Serve { index: Some(PathBuf::from("a.db")) })
        );
        assert_eq!(
            parse(args(&["index", "stats", "--index=b.db"])),
            Ok(Command::Stats { index: Some(PathBuf::from("b.db")) })
        );
        assert_eq!(
            parse(args(&["index", "build", "--idl", "idl", "--sdk=help", "--index", "x.db", "-q"])),
            Ok(Command::Build(BuildArgs {
                install: None,
                sdk: Some(PathBuf::from("help")),
                idl: Some(PathBuf::from("idl")),
                index: Some(PathBuf::from("x.db")),
                quiet: true,
            }))
        );
        assert_eq!(
            parse(args(&["index", "build", "--install", "C:/se"])),
            Ok(Command::Build(BuildArgs {
                install: Some(PathBuf::from("C:/se")),
                ..BuildArgs::default()
            }))
        );
    }

    #[test]
    fn usage_errors() {
        assert_eq!(err(&[]), "missing command");
        assert_eq!(err(&["build"]), "unknown command 'build'");
        assert_eq!(err(&["index"]), "missing index command: build or stats");
        assert_eq!(err(&["index", "drop"]), "unknown index command 'drop'");
        assert_eq!(err(&["serve", "--sdk", "x"]), "unknown option '--sdk' for serve");
        assert_eq!(err(&["index", "stats", "--quiet"]), "unknown option '--quiet' for stats");
        assert_eq!(err(&["index", "build", "--index"]), "--index needs a value");
        assert_eq!(err(&["index", "build", "--index", "--quiet"]), "--index needs a value");
        assert_eq!(err(&["index", "build", "--index="]), "--index needs a value");
        assert_eq!(err(&["index", "build", "--quiet=yes"]), "--quiet takes no value");
        assert_eq!(err(&["index", "build", "-q", "-q"]), "-q given twice");
        assert_eq!(err(&["index", "build", "--idl", "a", "--idl", "b"]), "--idl given twice");
        assert_eq!(
            err(&["index", "build", "--idl", "a", "--install", "b"]),
            "--idl and --install cannot be used together"
        );
        assert_eq!(err(&["serve", "extra"]), "unexpected argument 'extra'");
    }

    #[test]
    fn build_command_names_the_index_the_user_chose() {
        let path = PathBuf::from("x.db");
        assert_eq!(build_command(&path, Origin::Default), "solidedge-mcp index build");
        assert_eq!(
            build_command(&path, Origin::Flag),
            "solidedge-mcp index build --index \"x.db\""
        );
        assert_eq!(
            build_command(&path, Origin::Env),
            "solidedge-mcp index build (with SE_MCP_INDEX set as now)"
        );
    }

    #[test]
    fn run_reports_usage_errors_on_stderr_with_code_2() {
        let mut console = Console::new(Vec::new(), Vec::new());
        let env = paths::FixedEnv(&[]);
        assert_eq!(run(args(&["nope"]), &env, &mut console), EXIT_USAGE);
        let (out, err) = console.into_parts();
        assert!(out.is_empty());
        let err = String::from_utf8(err).unwrap();
        assert_eq!(
            err.replace("\r\n", "\n"),
            "solidedge-mcp: unknown command 'nope'\nRun 'solidedge-mcp --help' for usage.\n"
        );
    }

    #[test]
    fn help_and_version_go_to_stdout() {
        let env = paths::FixedEnv(&[]);
        let mut console = Console::new(Vec::new(), Vec::new());
        assert_eq!(run(args(&["--version"]), &env, &mut console), EXIT_OK);
        let (out, err) = console.into_parts();
        assert_eq!(String::from_utf8(out).unwrap(), "solidedge-mcp 0.0.0\n");
        assert!(err.is_empty());
    }
}
