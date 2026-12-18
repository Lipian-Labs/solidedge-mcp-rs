// SPDX-License-Identifier: MIT OR Apache-2.0
//! The binary's command line, run as a separate process: `index build --idl` with and without
//! help, `index stats`, usage errors and a missing index, with stdout and stderr kept apart.
//! Expected values are written by hand from the synthetic fixtures of `se-index`.

mod common;

use std::path::Path;
use std::process::{Command, Output};

use common::{scratch, sources};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// Run the binary with `args` and a clean environment for the variables it reads.
    /// The per-user data folder is a scratch folder, so no real per-user SDK or help cache is
    /// seen or written.
    pub(crate) fn run(args: &[&str]) -> Output {
        let data = scratch_data();
        Command::new(env!("CARGO_BIN_EXE_solidedge-mcp"))
            .args(args)
            .env_remove("SE_MCP_INDEX")
            .env_remove("SE_MCP_INSTALL")
            .env_remove("SE_MCP_SDK")
            .env_remove("SE_MCP_HELP_CACHE")
            .env_remove("SE_MCP_MODE")
            .env_remove("SE_MCP_AUDIT")
            .env("LOCALAPPDATA", &data)
            .output()
            .unwrap()
    }

    pub(crate) fn scratch_data() -> std::path::PathBuf {
        let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-cli-data");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap().replace("\r\n", "\n")
    }

    pub(crate) fn s(path: &Path) -> &str {
        path.to_str().unwrap()
    }
}

use support::*;

#[test]
fn build_with_help_then_stats() {
    let dir = scratch("cli-build-help");
    let src = sources(&dir);
    let index = dir.join("out").join("index.db");
    let out =
        run(&["index", "build", "--idl", s(&src.idl), "--sdk", s(&src.sdk), "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    // The report is on stdout; progress only on stderr.
    assert!(stdout.starts_with("Index built from idl.\nLibraries read: 3\n"), "{stdout}");
    assert!(stdout.contains("  FixtureLib (synthetic.idl): 9 types\n"), "{stdout}");
    assert!(stdout.contains("  GizmoLib (gizmo.idl): 11 types\n"), "{stdout}");
    assert!(stdout.contains("  OtherLib (other.idl): 1 types\n"), "{stdout}");
    assert!(stdout.contains("Types: 21  "), "{stdout}");
    // Nine FixtureLib API pages and one topic page.
    assert!(stdout.contains("Help pages read: 10 (skipped 0)\n"), "{stdout}");
    assert!(stdout.contains("  library pages: 1 matched, 0 unmatched\n"), "{stdout}");
    assert!(stdout.contains("  type pages: 2 matched, 1 unmatched\n"), "{stdout}");
    assert!(stdout.contains("  member-list pages: 1 matched, 0 unmatched\n"), "{stdout}");
    assert!(stdout.contains("  member pages: 0 matched, 4 unmatched\n"), "{stdout}");
    assert!(stdout.contains("(no-type 1, no-member 4)"), "{stdout}");
    assert!(stdout.contains("Guide topics: 1\n"), "{stdout}");
    assert!(stdout.contains("Table of contents entries: 6\n"), "{stdout}");
    // Two sources; two AssemblyInfo files, a designer file and a loose file are left out.
    assert!(stdout.contains("Samples: 2 files (left out 4)\n"), "{stdout}");
    // The SDK: the folder named, the parts used, the parts missing and where they belong.
    assert!(
        stdout.contains(&format!("SDK home: {} (named by --sdk)\n", src.sdk.display())),
        "{stdout}"
    );
    assert!(
        stdout.contains("SDK parts used: chm_extract (extracted help pages), API_Samples\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "Missing the sample programs, which add complete C#, Visual Basic and C++ sample \
             projects from the separate sample-programs download; it belongs at {}\\SDK\\Sample_Programs.\n",
            dir.display()
        )),
        "{stdout}"
    );
    assert!(!stdout.contains("Sample programs:"), "{stdout}");
    assert!(!stdout.contains("No help was added"), "{stdout}");
    assert!(!stdout.contains("reading "), "progress leaked to stdout: {stdout}");
    assert!(stderr.contains("reading gizmo.idl"), "{stderr}");
    assert!(!stderr.contains("Libraries read"), "{stderr}");
    assert!(index.is_file());

    let out = run(&["index", "stats", "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
    assert!(stdout.contains("Schema version: 2\n"), "{stdout}");
    assert!(stdout.contains("help_source: extracted\n"), "{stdout}");
    assert!(stdout.contains("sdk_parts: chm_extract, API_Samples\n"), "{stdout}");
    assert!(stdout.contains("sdk_missing: Advanced, Sample_Programs\n"), "{stdout}");
    assert!(stdout.contains("\nMissing the advanced SDK material, which "), "{stdout}");
    assert!(stdout.contains("source_kind: idl\n"), "{stdout}");
    assert!(stdout.contains(&format!("tool_version: {}\n", env!("CARGO_PKG_VERSION"))), "{stdout}");
    assert!(stdout.contains("built_at: 20"), "{stdout}");
    assert!(stdout.contains("  libraries            3\n"), "{stdout}");
    assert!(stdout.contains("  types                21\n"), "{stdout}");
    assert!(stdout.contains("  samples              2\n"), "{stdout}");
    assert!(stdout.contains("Help pages: 4 matched to signatures, 5 help-only\n"), "{stdout}");
}

#[test]
fn build_without_help_says_what_is_missing_and_quiet_is_quiet() {
    let dir = scratch("cli-build-plain");
    let src = sources(&dir);
    let index = dir.join("index.db");
    let out = run(&["index", "build", "--idl", s(&src.idl), "--index", s(&index), "--quiet"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(out.stderr.is_empty(), "--quiet printed: {}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains(
            "No help was added: remarks, examples, guides and samples are unavailable; \
             signatures and one-line descriptions work."
        ),
        "{stdout}"
    );
    // With --idl the registry is not asked; only the per-user SDK folder was looked at.
    let user_sdk = scratch_data().join("solidedge-mcp-rs").join("SDK");
    assert!(
        stdout.contains(&format!(
            "No SDK found (looked in: {}).
",
            user_sdk.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "Missing the SDK help file, which adds the reference pages, programming guides and \
             table of contents; it belongs at <Solid Edge install>\\SDK\\sesdk.chm.\n"
        ),
        "{stdout}"
    );
    assert!(stdout.contains("solidedge-mcp sdk install <downloaded archive>"), "{stdout}");

    let out = run(&["index", "stats", "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(0));
    assert!(text(&out.stdout).contains("No help was added"));
}

#[test]
fn a_failed_build_keeps_the_old_index() {
    let dir = scratch("cli-build-fail");
    let src = sources(&dir);
    let index = dir.join("index.db");
    assert_eq!(
        run(&["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"]).status.code(),
        Some(0)
    );
    let before = std::fs::read(&index).unwrap();

    // A folder with no IDL files.
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let out = run(&["index", "build", "--idl", s(&empty), "--index", s(&index), "-q"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("no *.idl files found in"), "{stderr}");
    assert!(stderr.contains("The existing index, if any, was left unchanged."), "{stderr}");

    // A folder whose only IDL file is not IDL.
    std::fs::write(empty.join("broken.idl"), "nothing to see").unwrap();
    let out = run(&["index", "build", "--idl", s(&empty), "--index", s(&index), "-q"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("none of the 1 signature files could be read; broken.idl:"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&index).unwrap(), before);
}

#[test]
fn bad_sources_fail_with_code_1() {
    let dir = scratch("cli-bad-sources");
    let index = dir.join("index.db");
    let missing = dir.join("missing");
    let out = run(&["index", "build", "--install", s(&missing), "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("installation folder"), "{}", text(&out.stderr));

    let src = sources(&dir);
    let out =
        run(&["index", "build", "--idl", s(&src.idl), "--sdk", s(&missing), "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains(&format!("the SDK path {} (from --sdk) does not exist", missing.display())),
        "{stderr}"
    );
    assert!(!index.exists());
}

#[test]
fn usage_errors_exit_2_on_stderr_only() {
    for args in [
        &[][..],
        &["frobnicate"][..],
        &["index"][..],
        &["index", "build", "--idl"][..],
        &["index", "stats", "--sdk", "x"][..],
        &["serve", "--quiet"][..],
        &["sdk"][..],
        &["sdk", "install"][..],
        &["sdk", "status", "extra"][..],
        &["sdk", "status", "--replace"][..],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(text(&out.stderr).contains("Run 'solidedge-mcp --help' for usage."), "{args:?}");
    }
    let out = run(&["--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(text(&out.stdout).contains("solidedge-mcp index build"));
    assert!(out.stderr.is_empty());
}

#[test]
fn stats_without_an_index_exits_1_and_says_how_to_build() {
    let dir = scratch("cli-stats-missing");
    let index = dir.join("nothing.db");
    let out = run(&["index", "stats", "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("no index at"), "{stderr}");
    assert!(stderr.contains("Build it first: solidedge-mcp index build --index"), "{stderr}");

    // Through SE_MCP_INDEX the hint names the variable instead of the path.
    let out = Command::new(env!("CARGO_BIN_EXE_solidedge-mcp"))
        .args(["index", "stats"])
        .env("SE_MCP_INDEX", &index)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("(with SE_MCP_INDEX set as now)"));
}

#[test]
fn tool_members_usage_errors_exit_2_and_a_missing_index_exits_1() {
    for args in [
        &["tool-members", "--out"][..],
        &["tool-members", "--names=yes"][..],
        &["tool-members", "--names", "--names"][..],
        &["tool-members", "--sdk", "x"][..],
        &["tool-members", "extra"][..],
        &["coverage", "--names"][..],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(text(&out.stderr).contains("Run 'solidedge-mcp --help' for usage."), "{args:?}");
    }
    let out = run(&["--help"]);
    let help = text(&out.stdout);
    assert!(help.contains("solidedge-mcp tool-members [--index <file>] [--out <file>] [--names]"));

    let dir = scratch("cli-tool-members-missing");
    let index = dir.join("nothing.db");
    let out = run(&["tool-members", "--index", s(&index)]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = text(&out.stderr);
    assert!(stderr.contains("no index at"), "{stderr}");
    assert!(stderr.contains("Build it first: solidedge-mcp index build --index"), "{stderr}");
}
