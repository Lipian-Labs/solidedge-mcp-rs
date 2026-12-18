// SPDX-License-Identifier: MIT OR Apache-2.0
//! The command line: `index build`, `index stats`, `sdk status`, `sdk install`, `coverage`,
//! `tool-members`, `update check`, `update install` and `serve`.
//!
//! The parser is written by hand: nine commands and twelve options do not need an
//! argument-parsing crate, and keeping it here keeps every byte of console output under
//! [`crate::output`]. Usage errors exit with code 2, runtime failures with 1.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use se_index::db::{DbError, Index};
use se_index::sdk::{SdkHome, SdkLocation, decompile_help};

use crate::audit::AuditSetting;
use crate::coverage::{self, CoverageArgs};
use crate::index_build::{self, BuildPlan, Decompiler, FoundSdk, SdkPlan, SignatureSource};
use crate::mode::Mode;
use crate::output::Console;
use crate::paths::{self, Env, Origin};
use crate::sdk::{self, Audience, InstallTarget, SdkView};
use crate::tool_members::{self, ToolMembersArgs};
use crate::update::{self, UpdateArgs};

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
  solidedge-mcp index build [--install <folder>] [--sdk <path>] [--index <file>] [--quiet]
  solidedge-mcp index build --idl <folder> [--sdk <path>] [--index <file>] [--quiet]
  solidedge-mcp index stats [--index <file>]
  solidedge-mcp sdk status [--sdk <path>] [--install <folder>]
  solidedge-mcp sdk install <archive or folder>... [--sdk <home>] [--install <folder>] [--replace]
  solidedge-mcp coverage [--index <file>] [--out <file>]
  solidedge-mcp tool-members [--index <file>] [--out <file>] [--names]
  solidedge-mcp update check
  solidedge-mcp update install [--dry-run] [--scope user|machine]
  solidedge-mcp serve [--index <file>]
  solidedge-mcp --help | --version

Commands:
  index build   Build the API index from the type libraries of the Solid Edge installation
                (Windows), with what the optional SDK holds: help pages (its help file is
                decompiled once, about a minute, then cached), samples and sample programs.
  index stats   Show what the index holds.
  sdk status    Show where the SDK is, which of its parts are there, and the next step.
  sdk install   Check the SDK downloads (archives, extracted folders or the help file) and
                unpack them into the SDK home. Never downloads anything.
  coverage      Count how much of the API in the index se_get and se_call can reach, and
                why the rest is refused (Markdown, counts only, no names).
  tool-members  For each se_ modeling tool, count the members of the API types it drives that
                it uses, offers as an option, leaves out as not applicable, or does not list
                yet (Markdown, counts only). Fails when a tool lists a member the index lacks.
  update check  Ask the project's GitHub releases for the latest version and compare it with
                this one. Downloads nothing.
  update install
                If a newer version exists: download its package and checksum file, check the
                SHA-256 (integrity only: the package is not code-signed) and run Windows
                Installer in the scope of this install. MCP clients must restart the server.
  serve         Run the MCP server on stdin/stdout (started by an MCP client).

Options:
  --install <folder>  The Solid Edge installation or its Program folder
                      (default: SE_MCP_INSTALL, else the registry).
  --sdk <path>        The SDK: its home, a folder holding an SDK folder, the help file, or an
                      extracted help folder (default: SE_MCP_SDK, else <installation>\\SDK, else
                      the per-user SDK folder, else none). A path that does not exist is an
                      error. For sdk install: the home to install into (default: SE_MCP_SDK,
                      else <installation>\\SDK when writable, else the per-user SDK folder).
  --idl <folder>      Developer option: read signatures from the *.idl files in a folder instead
                      of the type libraries. Works on every platform. The SDK lookup then uses
                      SE_MCP_INSTALL but not the registry.
  --index <file>      The index file (default: SE_MCP_INDEX, else the per-user data folder).
  --out <file>        coverage, tool-members: write the report to this file instead of stdout.
  --names             tool-members: also list the missing member names (for local use only).
  --replace           sdk install: replace parts already in the SDK home.
  --dry-run           update install: do everything but run the installer.
  --scope <scope>     update install: user or machine, when it cannot be told from the folder
                      this copy runs from.
  --quiet, -q         No progress on stderr.

Environment:
  SE_MCP_AUDIT        serve: the folder of the audit log, a record of every call of a tool
                      that can change something (default: audit in the per-user data folder).
                      Must be an absolute folder on a local drive.
  SE_MCP_HELP_CACHE   Where decompiled help is cached (default: next to the default index).
  SE_MCP_MODE         serve: readonly (default), engineer or full; engineer and full add the
                      se_sdk_install tool. Any other value means readonly.
  SE_MCP_TIMEOUT_MS   serve: how long each call to the running Solid Edge may take, in
                      milliseconds (default 10000, 100 to 600000).
  SE_MCP_UPDATE_CHECK off (or 0, false, no) switches update checks off: update check,
                      update install and se_update_status then make no request.
  SE_MCP_UPDATE_FEED  Another release feed URL, for tests and private mirrors only: https://,
                      or http://127.0.0.1 or http://localhost.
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
    /// `sdk status`.
    SdkStatus {
        /// `--sdk`.
        sdk: Option<PathBuf>,
        /// `--install`.
        install: Option<PathBuf>,
    },
    /// `sdk install`.
    SdkInstall(InstallArgs),
    /// `coverage`.
    Coverage(CoverageArgs),
    /// `tool-members`.
    ToolMembers(ToolMembersArgs),
    /// `update check` and `update install`.
    Update(UpdateArgs),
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

/// The arguments of `sdk install`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstallArgs {
    /// The archives, folders or help file to set up, in order.
    pub sources: Vec<PathBuf>,
    /// `--sdk`: the home to install into.
    pub sdk: Option<PathBuf>,
    /// `--install`.
    pub install: Option<PathBuf>,
    /// `--replace`.
    pub replace: bool,
}

/// What the commands use that tests replace: the help decompiler and the writability probe of
/// `sdk install`.
#[derive(Clone, Copy)]
pub struct Hooks<'a> {
    /// Decompiles the SDK help file for `index build` ([`decompile_help`] for real).
    pub decompile: Decompiler<'a>,
    /// Replaces the probe that tells whether the installation folder is writable; `None` probes
    /// for real.
    pub writable: Option<&'a dyn Fn(&Path) -> bool>,
}

impl fmt::Debug for Hooks<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hooks").field("writable", &self.writable.is_some()).finish_non_exhaustive()
    }
}

impl Hooks<'static> {
    /// The real decompiler and probe.
    #[must_use]
    pub fn real() -> Self {
        Self { decompile: &decompile_help, writable: None }
    }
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

/// One argument: an option with its inline value, or a positional value.
enum Arg {
    Option(String, Option<OsString>),
    Positional(OsString),
}

/// The arguments after the command.
struct Options {
    args: std::vec::IntoIter<OsString>,
}

impl Options {
    /// The next argument, `None` at the end.
    fn next(&mut self) -> Option<Result<Arg, UsageError>> {
        let arg = self.args.next()?;
        let Some(text) = arg.to_str() else {
            return Some(Ok(Arg::Positional(arg)));
        };
        if !text.starts_with('-') || text == "-" {
            return Some(Ok(Arg::Positional(arg)));
        }
        Some(Ok(match text.split_once('=') {
            Some((name, value)) if name.starts_with("--") => {
                Arg::Option(name.to_owned(), Some(OsString::from(value)))
            }
            _ => Arg::Option(text.to_owned(), None),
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

fn set_flag(slot: &mut bool, name: &str) -> Result<(), UsageError> {
    if *slot {
        return Err(usage(format!("{name} given twice")));
    }
    *slot = true;
    Ok(())
}

/// Parse the arguments after the program name.
///
/// # Errors
///
/// [`UsageError`] for a missing or unknown command, an unknown option, a missing value, an
/// option given twice, `--idl` together with `--install`, an unexpected argument, or
/// `sdk install` without a source.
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
        "sdk" => match args.next().as_deref().and_then(OsStr::to_str) {
            Some("status") => "status",
            Some("install") => "install",
            Some("-h" | "--help") => return Ok(Command::Help),
            Some(other) => return Err(usage(format!("unknown sdk command '{other}'"))),
            None => return Err(usage("missing sdk command: status or install")),
        },
        "coverage" => "coverage",
        "tool-members" => "tool-members",
        "update" => match args.next().as_deref().and_then(OsStr::to_str) {
            Some("check") => "update check",
            Some("install") => "update install",
            Some("-h" | "--help") => return Ok(Command::Help),
            Some(other) => return Err(usage(format!("unknown update command '{other}'"))),
            None => return Err(usage("missing update command: check or install")),
        },
        "serve" => "serve",
        other => return Err(usage(format!("unknown command '{other}'"))),
    };
    let mut options = Options { args: args.collect::<Vec<_>>().into_iter() };
    let mut build = BuildArgs::default();
    let mut install = InstallArgs::default();
    let mut out = None;
    let (mut dry_run, mut scope) = (false, None);
    let mut names = false;
    while let Some(next) = options.next() {
        let (name, inline) = match next? {
            Arg::Positional(value) if command == "install" => {
                install.sources.push(PathBuf::from(value));
                continue;
            }
            Arg::Positional(value) => {
                return Err(usage(format!("unexpected argument '{}'", value.display())));
            }
            Arg::Option(name, inline) => (name, inline),
        };
        let takes_value = matches!(
            name.as_str(),
            "--index" | "--install" | "--sdk" | "--idl" | "--out" | "--scope"
        );
        if !takes_value && inline.is_some() {
            return Err(usage(format!("{name} takes no value")));
        }
        match (command, name.as_str()) {
            (_, "-h" | "--help") => return Ok(Command::Help),
            ("build" | "stats" | "serve" | "coverage" | "tool-members", "--index") => {
                set_once(&mut build.index, &name, options.value(&name, inline)?)?;
            }
            ("build" | "status" | "install", "--install") => {
                set_once(&mut build.install, &name, options.value(&name, inline)?)?;
            }
            ("build" | "status" | "install", "--sdk") => {
                set_once(&mut build.sdk, &name, options.value(&name, inline)?)?;
            }
            ("build", "--idl") => set_once(&mut build.idl, &name, options.value(&name, inline)?)?,
            ("build", "--quiet" | "-q") => set_flag(&mut build.quiet, &name)?,
            ("install", "--replace") => set_flag(&mut install.replace, &name)?,
            ("coverage" | "tool-members", "--out") => {
                set_once(&mut out, &name, options.value(&name, inline)?)?;
            }
            ("tool-members", "--names") => set_flag(&mut names, &name)?,
            ("update install", "--dry-run") => set_flag(&mut dry_run, &name)?,
            ("update install", "--scope") => {
                set_once(&mut scope, &name, options.value(&name, inline)?)?;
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
        "coverage" => Ok(Command::Coverage(CoverageArgs { index: build.index, out })),
        "tool-members" => {
            Ok(Command::ToolMembers(ToolMembersArgs { index: build.index, out, names }))
        }
        "update check" => Ok(Command::Update(UpdateArgs::check())),
        "update install" => {
            let scope = scope.as_deref().map(|s| s.to_string_lossy().into_owned());
            UpdateArgs::install(dry_run, scope.as_deref()).map(Command::Update).map_err(UsageError)
        }
        "status" => Ok(Command::SdkStatus { sdk: build.sdk, install: build.install }),
        "install" => {
            if install.sources.is_empty() {
                return Err(usage(
                    "sdk install needs at least one downloaded archive, extracted folder or help \
                     file",
                ));
            }
            install.sdk = build.sdk;
            install.install = build.install;
            Ok(Command::SdkInstall(install))
        }
        _ => Ok(Command::Serve { index: build.index }),
    }
}

/// Parse and run one command line with the real [`Hooks`]. Returns the exit code.
pub fn run<O: Write, E: Write>(
    args: Vec<OsString>,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    run_with(args, env, console, Hooks::real())
}

/// [`run`] with the decompiler and the writability probe injected.
pub fn run_with<O: Write, E: Write>(
    args: Vec<OsString>,
    env: &dyn Env,
    console: &mut Console<O, E>,
    hooks: Hooks<'_>,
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
        Command::Build(args) => run_build(&args, env, console, hooks.decompile),
        Command::Stats { index } => run_stats(index, env, console),
        Command::SdkStatus { sdk, install } => {
            run_sdk_status(sdk.as_deref(), install.as_deref(), env, console)
        }
        Command::SdkInstall(args) => run_sdk_install(&args, env, console, hooks.writable),
        Command::Coverage(args) => coverage::run(&args, env, console),
        Command::ToolMembers(args) => tool_members::run(&args, env, console),
        Command::Update(args) => update::run(&args, env, console),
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
    decompile: Decompiler<'_>,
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
    let result = index_build::build_with(&plan, &mut progress, decompile);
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

/// How an explicit SDK path was named, for messages.
fn explicit_label(flag: Option<&Path>) -> &'static str {
    if flag.is_some() { "--sdk" } else { paths::SDK_ENV }
}

/// Where the installation root of the SDK lookup comes from: `--install`, `SE_MCP_INSTALL`, else
/// the registry ([`Origin::Default`]).
fn install_origin(flag: Option<&Path>, env: &dyn Env) -> Origin {
    paths::named_install(flag, env).map_or(Origin::Default, |(_, origin)| origin)
}

/// Resolve every source of a build the way `index build` does (the SDK lookup included); a
/// message for the user on failure. Public so the real-data test exercises the same discovery.
///
/// # Errors
///
/// A message for the user when a named path is missing or no installation is found.
pub fn plan_build(args: &BuildArgs, env: &dyn Env) -> Result<BuildPlan, String> {
    let (index, _) = paths::index_path(args.index.as_deref(), env).map_err(|e| e.to_string())?;
    let (signatures, install_root) = match &args.idl {
        Some(dir) => {
            (SignatureSource::Idl { dir: dir.clone() }, paths::sdk_install_root(None, env, false))
        }
        None => {
            let (program, root) = match paths::named_install(args.install.as_deref(), env) {
                Some((path, _)) => (
                    paths::program_dir(&path).map_err(|e| e.to_string())?,
                    Some(paths::install_root(&path)),
                ),
                None => {
                    let program = registry_install()
                        .ok_or_else(|| paths::PathError::NoInstall.to_string())?;
                    let root = program.parent().map(Path::to_path_buf);
                    (program, root)
                }
            };
            (SignatureSource::TypeLibraries { program }, root)
        }
    };
    let location = paths::locate_sdk(args.sdk.as_deref(), env, install_root.as_deref())
        .map_err(|e| e.to_string())?;
    let found = match location {
        SdkLocation::Found { home, source } => {
            FoundSdk::Home { status: SdkHome::inspect_as(&home, source), source }
        }
        SdkLocation::NotFound { tried } => FoundSdk::None { tried },
        SdkLocation::ExplicitMissing { path } => {
            return Err(paths::PathError::SdkNotFound { path, origin: Origin::Flag }.to_string());
        }
    };
    let sdk = SdkPlan {
        found,
        help_cache: paths::help_cache_dir(env).ok(),
        install_root,
        explicit_label: explicit_label(args.sdk.as_deref()),
    };
    Ok(BuildPlan { index, signatures, sdk })
}

fn run_sdk_status<O: Write, E: Write>(
    sdk_flag: Option<&Path>,
    install: Option<&Path>,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let root = paths::sdk_install_root(install, env, true);
    let location = match paths::locate_sdk(sdk_flag, env, root.as_deref()) {
        Ok(location) => location,
        Err(err) => return fail(console, &err.to_string()),
    };
    let origin = install_origin(install, env);
    let view = SdkView::new(location, root, origin, paths::user_sdk_home(env).ok().as_deref());
    for line in sdk::status_lines(&view, explicit_label(sdk_flag), Audience::Cli) {
        console.out(&line);
    }
    EXIT_OK
}

fn run_sdk_install<O: Write, E: Write>(
    args: &InstallArgs,
    env: &dyn Env,
    console: &mut Console<O, E>,
    writable: Option<&dyn Fn(&Path) -> bool>,
) -> u8 {
    let target = match paths::named_sdk(args.sdk.as_deref(), env) {
        Some((path, _)) => sdk::explicit_target(&path, explicit_label(args.sdk.as_deref())),
        None => {
            let root = paths::sdk_install_root(args.install.as_deref(), env, true);
            let fallback = paths::user_sdk_home(env).ok();
            sdk::choose(root.as_deref(), fallback.as_deref(), writable).map(|choice| {
                InstallTarget::Chosen {
                    choice,
                    install_root: root.clone(),
                    install_origin: install_origin(args.install.as_deref(), env),
                }
            })
        }
    };
    let target = match target {
        Ok(target) => target,
        Err(message) => return fail(console, &message),
    };
    console.err(&format!(
        "checking and unpacking {} source(s) into {}",
        args.sources.len(),
        target.home().display()
    ));
    let outcome = sdk::install(&args.sources, &target, args.replace, "--replace");
    for line in &outcome.lines {
        console.out(line);
    }
    if outcome.ok { EXIT_OK } else { EXIT_FAILURE }
}

/// The installation the registry knows.
fn registry_install() -> Option<PathBuf> {
    // `find_install_dir` reads SE_MCP_INSTALL first; it was found unset or empty above, and an
    // empty value makes it fall through to the registry as well.
    se_com::typelib::find_install_dir()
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
    let (audit, warning) = match AuditSetting::from_env(env) {
        Ok(found) => found,
        Err(err) => return fail(console, &err.to_string()),
    };
    warn(console, warning);
    let (mode, warning) = Mode::from_env(env);
    warn(console, warning);
    let (timeout, warning) = crate::backend::timeout_from_env(env);
    warn(console, warning);
    let options = crate::server::ServerOptions {
        index: path.clone(),
        build_command: build_command(&path, origin),
        mode,
        sdk: serve_sdk_settings(env),
        audit,
    };
    // Nothing attaches yet: the session starts on the first live tool call.
    let backend = std::sync::Arc::new(crate::backend::ComBackend::solid_edge(timeout));
    match crate::server::serve_stdio(options, backend) {
        Ok(()) => EXIT_OK,
        Err(err) => fail(console, &err),
    }
}

/// Show a start-up warning of `serve` on stderr, when there is one.
fn warn<O: Write, E: Write>(console: &mut Console<O, E>, warning: Option<String>) {
    if let Some(warning) = warning {
        console.err(&format!("{PROGRAM}: {warning}"));
    }
}

/// Where the SDK tools of `serve` look and install.
fn serve_sdk_settings(env: &dyn Env) -> crate::server::SdkSettings {
    crate::server::SdkSettings {
        explicit: paths::named_sdk(None, env).map(|(path, _)| path),
        install_root: paths::sdk_install_root(None, env, true),
        install_from_env: paths::named_install(None, env).is_some(),
        user_home: paths::user_sdk_home(env).ok(),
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
        // The workspace version, so a release bump does not have to edit this test.
        let expected = concat!("solidedge-mcp ", env!("CARGO_PKG_VERSION"), "\n");
        assert_eq!(String::from_utf8(out).unwrap(), expected);
        assert!(err.is_empty());
    }
}
