// SPDX-License-Identifier: MIT OR Apache-2.0
//! `update check` and `update install` through the command-line parser, and run on the fake
//! network and the fake Windows Installer.

use std::ffi::OsString;
use std::path::Path;

use super::*;
use crate::cli::{Command, EXIT_USAGE, USAGE, parse};
use crate::scratch::Scratch;
use crate::update::http::FetchError;
use crate::update::settings::Feed;
use crate::update::testing::{ABC_SHA256, FEED, FakeFetch, FakeRunner, release_json};

/// The running version of these tests.
const RUNNING: &str = "1.2.3";
/// The newer release the tests offer, and its assets' names and address.
const NEWER: &str = "v1.3.0";
const MSI: &str = "solidedge-mcp-1.3.0-x64.msi";
const BASE: &str = "https://github.com/o/r/releases/download/v1.3.0/";

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn err(list: &[&str]) -> String {
    parse(args(list)).unwrap_err().0
}

fn on() -> Settings {
    Settings::On(Feed { url: FEED.to_owned(), mirror: None })
}

/// The fake network of a newer release whose package is `abc` and whose checksum file holds
/// `checksum`.
fn newer(checksum: &str) -> FakeFetch {
    FakeFetch::default()
        .with(FEED, release_json(NEWER, BASE))
        .with(&format!("{BASE}{MSI}.sha256"), checksum)
        .with(&format!("{BASE}{MSI}"), "abc")
}

/// A machine whose per-user install folder holds the program, with a `msiexec.exe` stand-in.
struct Machine {
    scratch: Scratch,
}

impl Machine {
    fn new(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let system32 = scratch.path().join("Windows").join("System32");
        std::fs::create_dir_all(&system32).unwrap();
        std::fs::write(system32.join("msiexec.exe"), b"stand-in").unwrap();
        std::fs::create_dir_all(scratch.path().join("temp")).unwrap();
        Self { scratch }
    }

    fn root(&self) -> &Path {
        self.scratch.path()
    }

    fn folders(&self, exe_dir: &Path) -> Folders {
        Folders {
            exe_dir: Some(exe_dir.to_path_buf()),
            local_app_data: Some(self.root().join("Local")),
            program_files: Some(self.root().join("Program Files")),
            system_root: Some(self.root().join("Windows")),
        }
    }

    fn per_user_dir(&self) -> PathBuf {
        self.root().join("Local").join("Programs").join("solidedge-mcp")
    }

    fn temp(&self) -> PathBuf {
        self.root().join("temp")
    }

    /// How many run folders are left in the temporary folder.
    fn left_in_temp(&self) -> usize {
        std::fs::read_dir(self.temp()).unwrap().count()
    }
}

/// What one run printed and returned.
struct Ran {
    code: u8,
    out: String,
    err: String,
}

/// Runs `args` on `fetch`, `runner` and `machine` (program in the per-user folder unless
/// `exe_dir` says otherwise).
fn run_on(args: &UpdateArgs, fetch: &FakeFetch, runner: &FakeRunner, machine: &Machine) -> Ran {
    run_in(args, (fetch, runner), machine, &machine.per_user_dir())
}

fn run_in(
    args: &UpdateArgs,
    (fetch, runner): (&FakeFetch, &FakeRunner),
    machine: &Machine,
    exe_dir: &Path,
) -> Ran {
    let settings = on();
    let cx = Context {
        fetch,
        runner,
        settings: &settings,
        folders: machine.folders(exe_dir),
        temp: machine.temp(),
        running: RUNNING,
    };
    let mut console = Console::new(Vec::new(), Vec::new());
    let code = run_with(args, &cx, &mut console);
    let (out, err) = console.into_parts();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    Ran { code, out: text(out), err: text(err) }
}

fn install(dry_run: bool) -> UpdateArgs {
    UpdateArgs::install(dry_run, None).unwrap()
}

#[test]
fn the_parser_reads_both_commands_and_their_options() {
    let check = Command::Update(UpdateArgs::check());
    assert_eq!(parse(args(&["update", "check"])), Ok(check));
    assert_eq!(parse(args(&["update", "install"])), Ok(Command::Update(install(false))));
    assert_eq!(
        parse(args(&["update", "install", "--dry-run", "--scope=machine"])),
        Ok(Command::Update(UpdateArgs {
            action: UpdateAction::Install,
            dry_run: true,
            scope: Some(Scope::PerMachine),
        }))
    );
    assert_eq!(parse(args(&["update", "--help"])), Ok(Command::Help));
    assert!(USAGE.contains("solidedge-mcp update install [--dry-run] [--scope user|machine]"));
}

#[test]
fn the_parser_refuses_wrong_update_lines() {
    assert_eq!(err(&["update"]), "missing update command: check or install");
    assert_eq!(err(&["update", "now"]), "unknown update command 'now'");
    let unknown = "unknown option '--dry-run' for update check";
    assert_eq!(err(&["update", "check", "--dry-run"]), unknown);
    let wrong_scope = "--scope must be user or machine, not 'all'";
    assert_eq!(err(&["update", "install", "--scope", "all"]), wrong_scope);
    assert_eq!(err(&["update", "install", "--scope"]), "--scope needs a value");
    assert_eq!(err(&["update", "install", "--dry-run", "--dry-run"]), "--dry-run given twice");
    assert_eq!(err(&["update", "check", "extra"]), "unexpected argument 'extra'");
    let mut console = Console::new(Vec::new(), Vec::new());
    let code = crate::cli::run(args(&["update"]), &crate::paths::FixedEnv(&[]), &mut console);
    assert_eq!(code, EXIT_USAGE);
}

#[test]
fn check_says_how_the_running_version_stands() {
    let machine = Machine::new("update-check");
    let table = [
        (
            NEWER,
            "A newer version, 1.3.0, is available. Run `solidedge-mcp update install` to \
             install it.",
        ),
        ("v1.2.3", "This is the latest version."),
        ("v1.2.2", "This build is newer than the latest release."),
    ];
    for (tag, verdict) in table {
        let fetch = FakeFetch::default().with(FEED, release_json(tag, BASE));
        let ran = run_on(&UpdateArgs::check(), &fetch, &FakeRunner::default(), &machine);
        let latest = tag.trim_start_matches('v');
        let expected = format!("running version: 1.2.3\nlatest release:  {latest}\n{verdict}\n");
        assert_eq!((ran.code, ran.err.as_str()), (EXIT_OK, ""));
        assert_eq!(ran.out, expected);
        assert_eq!(fetch.asked(), [FEED], "a check downloads nothing");
    }
}

#[test]
fn a_check_that_gives_no_comparison_fails_with_its_reason() {
    let machine = Machine::new("update-check-fails");
    let draft = release_json(NEWER, BASE).replace(r#""draft": false"#, r#""draft": true"#);
    let pre = release_json(NEWER, BASE).replace(r#""prerelease": false"#, r#""prerelease": true"#);
    let table = [
        (FakeFetch::default().with(FEED, draft), "the latest release is a draft, which is ignored"),
        (FakeFetch::default().with(FEED, pre), "the latest release is a pre-release"),
        (
            FakeFetch::default().with(FEED, release_json("latest", BASE)),
            "tagged \"latest\", which is not a version this build understands",
        ),
        (
            FakeFetch::default().failing(FEED, FetchError::Network("connection refused".into())),
            "could not reach the release feed: the request failed: connection refused",
        ),
        (FakeFetch::default(), "the release feed has no published release (HTTP 404)"),
        (FakeFetch::default().failing(FEED, FetchError::Status(403)), "try again later"),
    ];
    for (fetch, reason) in table {
        let ran = run_on(&UpdateArgs::check(), &fetch, &FakeRunner::default(), &machine);
        assert_eq!(ran.code, EXIT_FAILURE, "{reason}");
        assert!(ran.out.is_empty(), "{}", ran.out);
        assert!(ran.err.starts_with("solidedge-mcp: ") && ran.err.contains(reason), "{}", ran.err);
    }
}

#[test]
fn switched_off_makes_no_request_for_either_command() {
    let machine = Machine::new("update-off");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
    let runner = FakeRunner::default();
    for args in [UpdateArgs::check(), install(false)] {
        let cx = Context {
            fetch: &fetch,
            runner: &runner,
            settings: &Settings::Off,
            folders: machine.folders(&machine.per_user_dir()),
            temp: machine.temp(),
            running: RUNNING,
        };
        let mut console = Console::new(Vec::new(), Vec::new());
        assert_eq!(run_with(&args, &cx, &mut console), EXIT_FAILURE);
        let (_, err) = console.into_parts();
        let err = String::from_utf8(err).unwrap();
        let expected = "update checks are switched off on this machine (SE_MCP_UPDATE_CHECK)";
        assert!(err.contains(expected), "{err}");
    }
    assert!(fetch.asked().is_empty());
    assert!(runner.ran().is_empty());
}

#[test]
fn install_verifies_then_runs_msiexec_in_the_detected_scope() {
    let machine = Machine::new("update-install");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}\n"));
    let runner = FakeRunner::default();
    let ran = run_on(&install(false), &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_OK, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("not who made it: the package is not code-signed"), "{}", ran.out);
    assert!(ran.out.contains(&format!("checksum matches: {ABC_SHA256}\n")), "{}", ran.out);
    assert!(ran.out.contains("Installing per user (from the folder this copy runs from)"));
    assert!(ran.out.contains("MCP clients that have the server open must restart it"));
    assert!(ran.out.ends_with("Windows Installer finished with exit code 0: installed\n"));
    let ran_once = runner.ran();
    assert_eq!(ran_once.len(), 1);
    let invocation = &ran_once[0];
    let msiexec = machine.root().join("Windows").join("System32").join("msiexec.exe");
    assert_eq!(invocation.program, msiexec);
    let shown: Vec<_> = invocation.args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(shown[0], "/i");
    assert!(shown[1].ends_with(MSI), "{}", shown[1]);
    assert_eq!(shown[2..], ["/passive", "/norestart", "ALLUSERS=2", "MSIINSTALLPERUSER=1"]);
    assert!(ran.out.contains(&format!("about to run: {}", invocation.display())));
    assert_eq!(machine.left_in_temp(), 0, "the run's folder is removed after the installer");
    let asked = [FEED.to_owned(), format!("{BASE}{MSI}.sha256"), format!("{BASE}{MSI}")];
    assert_eq!(fetch.asked(), asked);
}

#[test]
fn a_dry_run_prints_the_command_and_runs_nothing() {
    let machine = Machine::new("update-dry-run");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
    let runner = FakeRunner::default();
    let ran = run_on(&install(true), &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_OK, "{}", ran.err);
    assert!(ran.out.contains("about to run: "), "{}", ran.out);
    assert!(ran.out.contains("dry run: the installer was not run"), "{}", ran.out);
    assert!(runner.ran().is_empty());
    assert_eq!(machine.left_in_temp(), 1, "the verified package stays for the user");
}

#[test]
fn a_per_machine_copy_says_windows_asks_for_elevation() {
    let machine = Machine::new("update-machine");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
    let runner = FakeRunner::default();
    let exe_dir = machine.root().join("Program Files").join("solidedge-mcp");
    let ran = run_in(&install(false), (&fetch, &runner), &machine, &exe_dir);
    assert_eq!(ran.code, EXIT_OK, "{}", ran.err);
    let expected = "Installing per machine (from the folder this copy runs from): this needs an \
                    elevated prompt, and Windows will ask for it.";
    assert!(ran.out.contains(expected), "{}", ran.out);
    assert_eq!(runner.ran()[0].args.last().unwrap(), "ALLUSERS=1");
}

#[test]
fn a_copy_elsewhere_needs_the_scope_option_and_downloads_nothing_without_it() {
    let machine = Machine::new("update-elsewhere");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
    let runner = FakeRunner::default();
    let elsewhere = machine.root().join("target").join("release");
    let ran = run_in(&install(false), (&fetch, &runner), &machine, &elsewhere);
    assert_eq!(ran.code, EXIT_FAILURE);
    assert!(ran.err.contains("Run again with --scope user or --scope machine"), "{}", ran.err);
    assert_eq!(fetch.asked(), [FEED]);
    let with_scope = UpdateArgs::install(false, Some("user")).unwrap();
    let ran = run_in(&with_scope, (&fetch, &runner), &machine, &elsewhere);
    assert_eq!(ran.code, EXIT_OK, "{}", ran.err);
    assert!(ran.out.contains("Installing per user (from --scope)"), "{}", ran.out);
    assert_eq!(runner.ran().len(), 1);
}

#[test]
fn a_scope_option_that_agrees_with_the_detected_scope_goes_on() {
    let machine = Machine::new("update-scope-agrees");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
    let runner = FakeRunner::default();
    let args = UpdateArgs::install(false, Some("user")).unwrap();
    let ran = run_on(&args, &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_OK, "{}", ran.err);
    assert!(ran.out.contains("Installing per user (from the folder this copy runs from)"));
    assert_eq!(runner.ran().len(), 1);
}

#[test]
fn a_scope_option_against_the_detected_scope_is_refused_before_any_download() {
    let machine = Machine::new("update-scope-conflict");
    let runner = FakeRunner::default();
    let machine_dir = machine.root().join("Program Files").join("solidedge-mcp");
    let table = [
        ("machine", machine.per_user_dir(), "installed per user; --scope machine is refused"),
        ("user", machine_dir, "installed per machine; --scope user is refused"),
    ];
    for (asked, exe_dir, expected) in table {
        let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
        let args = UpdateArgs::install(false, Some(asked)).unwrap();
        let ran = run_in(&args, (&fetch, &runner), &machine, &exe_dir);
        assert_eq!(ran.code, EXIT_FAILURE);
        assert!(ran.err.contains(expected), "{}", ran.err);
        assert!(ran.err.contains("Uninstall it first to change scope."), "{}", ran.err);
        assert_eq!(fetch.asked(), [FEED], "nothing is downloaded");
        assert_eq!(machine.left_in_temp(), 0);
    }
    assert!(runner.ran().is_empty());
}

#[test]
fn nothing_is_installed_when_no_newer_release_exists() {
    let machine = Machine::new("update-same");
    let fetch = FakeFetch::default().with(FEED, release_json("v1.2.3", BASE));
    let runner = FakeRunner::default();
    let ran = run_on(&install(false), &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_OK);
    assert!(ran.out.ends_with("This is the latest version.\nNothing to install.\n"), "{}", ran.out);
    assert_eq!(fetch.asked(), [FEED]);
    assert!(runner.ran().is_empty());
}

#[test]
fn a_missing_asset_or_a_foreign_host_stops_before_any_download() {
    let machine = Machine::new("update-assets");
    let asset = format!(r#"{{"name": "{MSI}", "browser_download_url": "{BASE}{MSI}"}}"#);
    let only_msi = format!(r#"{{"tag_name": "{NEWER}", "assets": [{asset}]}}"#);
    let foreign = release_json(NEWER, "https://downloads.example.test/");
    let table = [
        (only_msi, format!("the release v1.3.0 has no file named {MSI}.sha256")),
        (foreign, "which is not one of the allowed hosts; nothing was downloaded".to_owned()),
    ];
    for (json, reason) in table {
        let fetch = FakeFetch::default().with(FEED, json);
        let runner = FakeRunner::default();
        let ran = run_on(&install(false), &fetch, &runner, &machine);
        assert_eq!(ran.code, EXIT_FAILURE);
        assert!(ran.err.contains(&reason), "{}", ran.err);
        assert_eq!(fetch.asked(), [FEED]);
        assert!(runner.ran().is_empty());
        assert_eq!(machine.left_in_temp(), 0);
    }
}

#[test]
fn a_checksum_mismatch_deletes_the_package_and_runs_nothing() {
    let machine = Machine::new("update-mismatch");
    let wrong = "0".repeat(64);
    let fetch = newer(&format!("{wrong}  {MSI}"));
    let runner = FakeRunner::default();
    let ran = run_on(&install(false), &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_FAILURE);
    let expected = "does not match its published checksum; it was deleted and nothing was run";
    assert!(ran.err.contains(expected), "{}", ran.err);
    assert!(ran.err.contains(&format!("published: {wrong}\n")), "{}", ran.err);
    assert!(ran.err.contains(&format!("download:  {ABC_SHA256}\n")), "{}", ran.err);
    assert!(runner.ran().is_empty());
    assert_eq!(machine.left_in_temp(), 0);
}

#[test]
fn a_rejected_package_that_cannot_be_deleted_is_named_and_not_run() {
    let machine = Machine::new("update-mismatch-kept");
    let wrong = "0".repeat(64);
    let fetch = newer(&format!("{wrong}  {MSI}")).holding(&format!("{BASE}{MSI}"));
    let runner = FakeRunner::default();
    let ran = run_on(&install(false), &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_FAILURE);
    assert!(!ran.err.contains("it was deleted"), "{}", ran.err);
    assert!(ran.err.contains("does not match its published checksum; it could not be deleted ("));
    assert!(ran.err.contains(": do not run it. Nothing was run\n"), "{}", ran.err);
    assert!(ran.err.contains(MSI), "{}", ran.err);
    assert!(runner.ran().is_empty());
    assert_eq!(machine.left_in_temp(), 1, "the folder holding the package is left alone");
}

#[test]
fn a_checksum_file_that_does_not_parse_runs_nothing() {
    let machine = Machine::new("update-bad-checksum");
    for checksum in ["not a checksum", &format!("{ABC_SHA256}  other.msi")] {
        let fetch = newer(checksum);
        let runner = FakeRunner::default();
        let ran = run_on(&install(false), &fetch, &runner, &machine);
        assert_eq!(ran.code, EXIT_FAILURE, "{checksum}");
        assert!(ran.err.contains("the checksum file"), "{}", ran.err);
        assert!(ran.err.ends_with("; nothing was run\n"), "{}", ran.err);
        assert!(runner.ran().is_empty());
        assert_eq!(fetch.asked().len(), 2, "the package itself is not downloaded");
        assert_eq!(machine.left_in_temp(), 0);
    }
}

#[test]
fn a_failed_installer_fails_the_command() {
    let machine = Machine::new("update-installer-fails");
    let fetch = newer(&format!("{ABC_SHA256}  {MSI}"));
    let runner = FakeRunner::answering(1603);
    let ran = run_on(&install(false), &fetch, &runner, &machine);
    assert_eq!(ran.code, EXIT_FAILURE);
    assert!(ran.err.contains("Windows Installer finished with exit code 1603: a fatal error"));
}
