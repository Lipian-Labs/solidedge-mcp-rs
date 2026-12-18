// SPDX-License-Identifier: MIT OR Apache-2.0
//! `solidedge-mcp update check` and `solidedge-mcp update install`.
//!
//! `check` reads the feed and says how the running version stands. `install` checks; when a
//! newer release exists it works out the install scope and Windows Installer's path first, then
//! downloads the checksum file and the package into a new folder under the temporary folder,
//! verifies the package, prints the command and runs it, waiting for its exit code. A package
//! that fails its check is deleted and nothing runs. `--dry-run` stops before running.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::check::{Checked, check};
use super::download::{Assets, Cleanup, Downloaded, fetch_verified, find_assets, new_run_dir};
use super::http::{Fetch, HttpFetch};
use super::install::{Folders, Invocation, ProcessRunner, Runner, Scope, outcome};
use super::settings::Settings;
use super::verify::{Rejected, TRUST_NOTE};
use super::version::Standing;
use crate::cli::{EXIT_FAILURE, EXIT_OK, PROGRAM};
use crate::output::Console;
use crate::paths::Env;

/// What the running server must do after an update.
pub const RESTART_NOTE: &str = "The installer replaces solidedge-mcp.exe: MCP clients that have \
     the server open must restart it afterwards (close them first to avoid a file in use).";

/// Which update command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateAction {
    /// `update check`.
    Check,
    /// `update install`.
    Install,
}

/// The arguments of `update check` and `update install`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateArgs {
    /// Which command.
    pub action: UpdateAction,
    /// `--dry-run` (install only): everything but running the installer.
    pub dry_run: bool,
    /// `--scope` (install only): the scope when it cannot be read from the program's folder.
    pub scope: Option<Scope>,
}

impl UpdateArgs {
    /// `update check`.
    #[must_use]
    pub fn check() -> Self {
        Self { action: UpdateAction::Check, dry_run: false, scope: None }
    }

    /// `update install` with its options.
    ///
    /// # Errors
    ///
    /// A message when `--scope` is neither `user` nor `machine`.
    pub fn install(dry_run: bool, scope: Option<&str>) -> Result<Self, String> {
        let scope = scope.map(Scope::parse).transpose()?;
        Ok(Self { action: UpdateAction::Install, dry_run, scope })
    }
}

/// What the commands use, injected by tests.
pub(crate) struct Context<'a> {
    /// The network.
    pub(crate) fetch: &'a dyn Fetch,
    /// Starts Windows Installer.
    pub(crate) runner: &'a dyn Runner,
    /// The off switch and the feed.
    pub(crate) settings: &'a Settings,
    /// Where the program is, and the system folders.
    pub(crate) folders: Folders,
    /// The folder the run's download folder is created in.
    pub(crate) temp: PathBuf,
    /// The running version.
    pub(crate) running: &'a str,
}

/// Runs `update check` or `update install` for real and returns the exit code.
pub fn run<O: Write, E: Write>(
    args: &UpdateArgs,
    env: &dyn Env,
    console: &mut Console<O, E>,
) -> u8 {
    let settings = Settings::from_env(env);
    let fetch = HttpFetch::new(settings.allow_list());
    let context = Context {
        fetch: &fetch,
        runner: &ProcessRunner,
        settings: &settings,
        folders: Folders::from_env(env),
        temp: std::env::temp_dir(),
        running: env!("CARGO_PKG_VERSION"),
    };
    run_with(args, &context, console)
}

/// [`run`] with everything injected.
pub(crate) fn run_with<O: Write, E: Write>(
    args: &UpdateArgs,
    cx: &Context<'_>,
    console: &mut Console<O, E>,
) -> u8 {
    let checked = match check(cx.fetch, cx.settings, cx.running) {
        Ok(checked) => checked,
        Err(err) => return fail(console, &err.to_string()),
    };
    for line in check_lines(&checked) {
        console.out(&line);
    }
    match args.action {
        UpdateAction::Check => EXIT_OK,
        UpdateAction::Install if checked.standing != Standing::Newer => {
            console.out("Nothing to install.");
            EXIT_OK
        }
        UpdateAction::Install => install(args, cx, &checked, console),
    }
}

fn fail<O: Write, E: Write>(console: &mut Console<O, E>, message: &str) -> u8 {
    console.err(&format!("{PROGRAM}: {message}"));
    EXIT_FAILURE
}

/// The three lines of a check: running version, latest release, what to do.
fn check_lines(checked: &Checked) -> [String; 3] {
    let latest = checked.latest;
    let verdict = match checked.standing {
        Standing::UpToDate => "This is the latest version.".to_owned(),
        Standing::Newer => format!(
            "A newer version, {latest}, is available. Run `{PROGRAM} update install` to install it."
        ),
        Standing::Older => "This build is newer than the latest release.".to_owned(),
    };
    [format!("running version: {}", checked.running), format!("latest release:  {latest}"), verdict]
}

/// What an install needs before anything is downloaded.
struct Plan {
    scope: Scope,
    /// Whether the scope was read from the program's folder (else `--scope` named it).
    detected: bool,
    msiexec: PathBuf,
    assets: Assets,
}

/// The scope to install in, and whether it was read from the program's folder. A detected
/// scope wins: `--scope` may only agree with it, and is used as given when none is detected.
fn choose_scope(requested: Option<Scope>, folders: &Folders) -> Result<(Scope, bool), String> {
    match (requested, folders.detect_scope()) {
        (Some(asked), Some(found)) if asked != found => Err(format!(
            "this copy is installed {}; --scope {} is refused. Uninstall it first to change \
             scope.",
            found.words(),
            asked.option_value()
        )),
        (_, Some(found)) => Ok((found, true)),
        (Some(asked), None) => Ok((asked, false)),
        (None, None) => {
            let place = folders
                .exe_dir
                .as_ref()
                .map_or_else(|| "an unknown folder".to_owned(), |dir| dir.display().to_string());
            Err(format!(
                "cannot tell whether this copy is installed per user or per machine: it runs \
                 from {place}, which is not the installer's default folder for either. Run \
                 again with --scope user or --scope machine (the package then goes to that \
                 scope's default folder)."
            ))
        }
    }
}

/// Works out the scope, Windows Installer's path and the two assets.
fn plan(args: &UpdateArgs, cx: &Context<'_>, checked: &Checked) -> Result<Plan, String> {
    let (scope, detected) = choose_scope(args.scope, &cx.folders)?;
    let msiexec = cx.folders.msiexec()?;
    let assets = find_assets(&checked.release, checked.latest, &cx.settings.allow_list())?;
    Ok(Plan { scope, detected, msiexec, assets })
}

/// Plans, downloads, verifies and runs the installer for a newer release.
fn install<O: Write, E: Write>(
    args: &UpdateArgs,
    cx: &Context<'_>,
    checked: &Checked,
    console: &mut Console<O, E>,
) -> u8 {
    let plan = match plan(args, cx, checked) {
        Ok(plan) => plan,
        Err(message) => return fail(console, &message),
    };
    let dir = match new_run_dir(&cx.temp) {
        Ok(dir) => dir,
        Err(message) => return fail(console, &message),
    };
    console.out(TRUST_NOTE);
    console.err(&format!("downloading {} into {}", plan.assets.msi.name, dir.display()));
    let package = match fetch_verified(cx.fetch, &plan.assets, &dir) {
        Ok(Downloaded::Verified { path, verified }) => {
            console.out(&format!("checksum matches: {}", verified.sha256));
            path
        }
        Ok(Downloaded::Rejected { rejected, cleanup }) => {
            if cleanup == Cleanup::Deleted {
                remove_run_dir(&dir, console);
            }
            return rejected_package(&rejected, &cleanup, console);
        }
        Err(message) => {
            remove_run_dir(&dir, console);
            return fail(console, &format!("{message}; nothing was run"));
        }
    };
    let step = Launch {
        dry_run: args.dry_run,
        runner: cx.runner,
        plan: &plan,
        package: &package,
        dir: &dir,
    };
    launch(&step, console)
}

/// Says why a package was rejected and whether it was deleted. Nothing was run.
fn rejected_package<O: Write, E: Write>(
    rejected: &Rejected,
    cleanup: &Cleanup,
    console: &mut Console<O, E>,
) -> u8 {
    let fate = match cleanup {
        Cleanup::Deleted => "it was deleted and nothing was run".to_owned(),
        Cleanup::Kept { path, reason } => format!(
            "it could not be deleted ({reason}) and is still at {}: do not run it. Nothing was \
             run",
            path.display()
        ),
    };
    match rejected {
        Rejected::Mismatch { expected, actual } => {
            let message =
                format!("the downloaded package does not match its published checksum; {fate}");
            let code = fail(console, &message);
            console.err(&format!("published: {expected}"));
            console.err(&format!("download:  {actual}"));
            code
        }
        Rejected::Unreadable(reason) => {
            fail(console, &format!("cannot read the downloaded package ({reason}); {fate}"))
        }
    }
}

/// Removes the run's download folder, saying so when that fails.
fn remove_run_dir<O: Write, E: Write>(dir: &Path, console: &mut Console<O, E>) {
    if let Err(err) = std::fs::remove_dir_all(dir) {
        console.err(&format!("{PROGRAM}: could not remove {}: {err}", dir.display()));
    }
}

/// The verified package and what to run it with.
struct Launch<'a> {
    dry_run: bool,
    runner: &'a dyn Runner,
    plan: &'a Plan,
    package: &'a Path,
    dir: &'a Path,
}

/// Prints the installer command and runs it (unless a dry run), waiting for its exit code.
fn launch<O: Write, E: Write>(step: &Launch<'_>, console: &mut Console<O, E>) -> u8 {
    let plan = step.plan;
    let invocation = Invocation::msiexec(&plan.msiexec, step.package, plan.scope);
    console.out(&scope_line(plan));
    console.out(RESTART_NOTE);
    console.out(&format!("about to run: {}", invocation.display()));
    if step.dry_run {
        console.out(&format!(
            "dry run: the installer was not run; the verified package stays in {}",
            step.dir.display()
        ));
        return EXIT_OK;
    }
    let result = step.runner.run(&invocation);
    remove_run_dir(step.dir, console);
    match result {
        Ok(Some(code)) => {
            let (installed, words) = outcome(code);
            let line = format!("Windows Installer finished with exit code {code}: {words}");
            if installed {
                console.out(&line);
                EXIT_OK
            } else {
                fail(console, &line)
            }
        }
        Ok(None) => fail(console, "Windows Installer ended without an exit code"),
        Err(err) => fail(console, &format!("cannot start Windows Installer: {err}")),
    }
}

/// The scope, how it was found, and whether Windows asks for elevation.
fn scope_line(plan: &Plan) -> String {
    let how = if plan.detected { "from the folder this copy runs from" } else { "from --scope" };
    let elevation = match plan.scope {
        Scope::PerUser => "no administrator rights are needed",
        Scope::PerMachine => "this needs an elevated prompt, and Windows will ask for it",
    };
    format!("Installing {} ({how}): {elevation}.", plan.scope.words())
}

#[cfg(test)]
mod tests;
