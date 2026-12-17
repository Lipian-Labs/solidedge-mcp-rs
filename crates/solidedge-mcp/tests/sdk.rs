// SPDX-License-Identifier: MIT OR Apache-2.0
//! The SDK on the command line, run in process with an injected environment, help decompiler and
//! writability probe: `sdk status` for a full, partial and missing SDK; `index build` finding the
//! SDK by itself (compiled help, extracted help, samples only, a failed decompile, the per-user
//! folder, an explicit path that does not exist); `sdk install` placing, skipping, replacing,
//! refusing and falling back to the per-user folder. Every SDK file is invented and written at
//! test time; expected text is written by hand.

mod common;

use std::cell::Cell;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use se_index::sdk::{SdkError, decompile_help_with};
use solidedge_mcp::cli::{Hooks, run_with};
use solidedge_mcp::output::Console;
use solidedge_mcp::paths::FixedEnv;
use solidedge_mcp::sdk;

use common::{
    fixture_decompiler, fixture_help_into, programs_archive, scratch, sdk_archive, sdk_home,
    sources,
};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    pub(crate) struct Ran {
        pub(crate) code: u8,
        pub(crate) out: String,
        pub(crate) err: String,
    }

    /// Run a command line in process with exactly the variables `vars`.
    pub(crate) fn run_in(args: &[&str], vars: &[(&str, &Path)], hooks: Hooks<'_>) -> Ran {
        let owned: Vec<(String, String)> =
            vars.iter().map(|(k, v)| ((*k).to_owned(), v.display().to_string())).collect();
        let pairs: Vec<(&str, &str)> =
            owned.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let env = FixedEnv(&pairs);
        let mut console = Console::new(Vec::new(), Vec::new());
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let code = run_with(args, &env, &mut console, hooks);
        let (out, err) = console.into_parts();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap().replace("\r\n", "\n");
        Ran { code, out: text(out), err: text(err) }
    }

    pub(crate) fn hooks() -> Hooks<'static> {
        Hooks { decompile: &fixture_decompiler, writable: None }
    }

    pub(crate) fn s(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    /// A test folder with an installation root (no SDK yet) and a per-user data folder.
    pub(crate) struct Place {
        pub(crate) dir: PathBuf,
        pub(crate) root: PathBuf,
        pub(crate) data: PathBuf,
    }

    /// `text` with every occurrence of the given folders (as displayed) replaced by `<path>`, so
    /// a check that the tool's own words are ASCII does not fail on a checkout or scratch folder
    /// whose path is not ASCII.
    pub(crate) fn mask_paths(text: &str, folders: &[&Path]) -> String {
        let mut masked = text.to_owned();
        for folder in folders {
            let shown = folder.display().to_string();
            masked = masked.replace(&shown, "<path>");
            masked = masked.replace(&shown.replace('\\', "/"), "<path>");
        }
        masked
    }

    impl Place {
        /// `text` with the scratch place and the checkout masked (see [`mask_paths`]).
        pub(crate) fn mask(&self, text: &str) -> String {
            let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
            let workspace = crate_dir.ancestors().nth(2).unwrap_or(crate_dir);
            mask_paths(text, &[&self.dir, workspace])
        }

        pub(crate) fn new(name: &str) -> Self {
            let dir = scratch(name);
            let root = dir.join("install");
            let data = dir.join("data");
            fs::create_dir_all(root.join("Program")).unwrap();
            fs::create_dir_all(&data).unwrap();
            Self { dir, root, data }
        }

        pub(crate) fn sdk(&self) -> PathBuf {
            self.root.join("SDK")
        }

        pub(crate) fn user_sdk(&self) -> PathBuf {
            self.data.join("solidedge-mcp-rs").join("SDK")
        }

        /// `SE_MCP_INSTALL` and the data folder.
        pub(crate) fn vars(&self) -> Vec<(&'static str, &Path)> {
            vec![("SE_MCP_INSTALL", self.root.as_path()), ("LOCALAPPDATA", self.data.as_path())]
        }
    }

    pub(crate) const HELP_MISSING: &str = "Missing the SDK help file, which adds the reference \
        pages, programming guides and table of contents; it belongs at ";
    pub(crate) const API_MISSING: &str = "Missing the API samples, which add short C# and Visual \
        Basic samples showing the API in use; it belongs at ";
    pub(crate) const ADVANCED_MISSING: &str = "Missing the advanced SDK material, which completes \
        the SDK copy with its advanced material; it belongs at ";
    pub(crate) const PROGRAMS_MISSING: &str = "Missing the sample programs, which add complete \
        C#, Visual Basic and C++ sample projects from the separate sample-programs download; it \
        belongs at ";
}

use support::*;

#[test]
fn status_of_a_full_sdk() {
    let p = Place::new("sdk-status-full");
    sdk_home(&p.sdk(), true, true, true, true);
    let ran = run_in(&["sdk", "status", "--install", s(&p.root)], &p.vars()[1..], hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let home = p.sdk();
    let expected = format!(
        "SDK home: {h} (the installation's SDK folder)\n\
         Found the SDK help file: {h}\\sesdk.chm\n\
         Found the API samples: {h}\\API_Samples\n\
         Found the advanced SDK material: {h}\\Advanced\n\
         Found the sample programs: {h}\\Sample_Programs\n\
         Next step: run `solidedge-mcp index build --install \"{r}\"` to index it (the first \
         build decompiles the help file, about a minute).\n",
        h = home.display(),
        r = p.root.display()
    );
    assert_eq!(ran.out, expected);
    assert!(ran.err.is_empty(), "{}", ran.err);
}

#[test]
fn status_of_a_partial_sdk_says_where_each_missing_part_goes() {
    let p = Place::new("sdk-status-partial");
    sdk_home(&p.sdk(), false, true, false, false);
    let ran = run_in(&["sdk", "status"], &p.vars(), hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let h = p.sdk().display().to_string();
    let r = p.root.display();
    let expected = format!(
        "SDK home: {h} (the installation's SDK folder)\n\
         Found the API samples: {h}\\API_Samples\n\
         {HELP_MISSING}{h}\\sesdk.chm.\n\
         {ADVANCED_MISSING}{h}\\Advanced.\n\
         {PROGRAMS_MISSING}{h}\\Sample_Programs.\n\
         Next step: add the missing parts with `solidedge-mcp sdk install <archive or folder>...` \
         with SE_MCP_INSTALL still set (or `solidedge-mcp sdk install <archive or folder>... \
         --install \"{r}\"`) (the SDK download or the sample-programs download), then run \
         `solidedge-mcp index build` with SE_MCP_INSTALL still set (or `solidedge-mcp index build \
         --install \"{r}\"`). What is there is already indexed by the same command.\n"
    );
    assert_eq!(ran.out, expected);
}

#[test]
fn status_without_any_sdk_lists_the_places_tried_and_exits_0() {
    let p = Place::new("sdk-status-none");
    let ran = run_in(&["sdk", "status"], &p.vars(), hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let r = p.root.display().to_string();
    let expected = format!(
        "No SDK home found. The SDK is optional: without it every lookup works from the type \
         libraries, without remarks, examples, guides and samples.\n\
         Looked in: {r}\\SDK, {u}\n\
         {HELP_MISSING}{r}\\SDK\\sesdk.chm.\n\
         {API_MISSING}{r}\\SDK\\API_Samples.\n\
         {ADVANCED_MISSING}{r}\\SDK\\Advanced.\n\
         {PROGRAMS_MISSING}{r}\\SDK\\Sample_Programs.\n\
         Next step: download the Solid Edge SDK and the sample programs from Siemens (a login is \
         needed; this tool never downloads them), then run `solidedge-mcp sdk install <archive \
         or folder>...` with SE_MCP_INSTALL still set (or `solidedge-mcp sdk install <archive or \
         folder>... --install \"{r}\"`), naming the downloaded archives, or extract them into \
         the layout above by hand. Then run `solidedge-mcp index build` with SE_MCP_INSTALL still set (or \
         `solidedge-mcp index build --install \"{r}\"`).\n",
        u = p.user_sdk().display()
    );
    assert_eq!(ran.out, expected);

    // An explicit path that does not exist is an error, not a report of the fallback.
    let typo = p.dir.join("typo");
    let mut vars = p.vars();
    vars.push(("SE_MCP_SDK", typo.as_path()));
    let ran = run_in(&["sdk", "status"], &vars, hooks());
    assert_eq!(ran.code, 1);
    assert!(ran.out.is_empty(), "{}", ran.out);
    assert!(
        ran.err
            .contains(&format!("the SDK path {} (from SE_MCP_SDK) does not exist", typo.display())),
        "{}",
        ran.err
    );
}

#[test]
fn build_finds_the_sdk_under_the_installation_and_decompiles_once() {
    let p = Place::new("sdk-build-compiled");
    let src = sources(&p.dir);
    sdk_home(&p.sdk(), true, true, true, true);
    let index = p.dir.join("index.db");
    let calls = Cell::new(0u32);
    let counting = |chm: &Path, cache: &Path| -> Result<PathBuf, SdkError> {
        decompile_help_with(chm, cache, |_, out| {
            calls.set(calls.get() + 1);
            fixture_help_into(out);
            Ok(())
        })
    };
    let hooks = Hooks { decompile: &counting, writable: None };
    let args = ["index", "build", "--idl", s(&src.idl), "--index", s(&index)];
    let ran = run_in(&args, &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    let h = p.sdk().display().to_string();
    assert!(out.contains(&format!("SDK home: {h} (the installation's SDK folder)\n")), "{out}");
    assert!(
        out.contains(
            "SDK parts used: sesdk.chm (decompiled into the help cache), API_Samples, \
             Sample_Programs\n"
        ),
        "{out}"
    );
    assert!(out.contains("SDK parts found but not indexed: Advanced\n"), "{out}");
    assert!(!out.contains("Missing "), "{out}");
    assert!(out.contains("Help pages read: 10 (skipped 0)\n"), "{out}");
    assert!(out.contains("Table of contents entries: 6\n"), "{out}");
    assert!(out.contains("Samples: 2 files (left out 4)\n"), "{out}");
    assert!(
        out.contains("Sample programs: 3 files: C# 1, C++ 1, Visual Basic 6 1 (left out 0)\n"),
        "{out}"
    );
    assert!(ran.err.contains("the first run takes about a minute"), "{}", ran.err);
    assert_eq!(calls.get(), 1);
    // The cache is in the per-user data folder, next to where the default index lives.
    let cache = p.data.join("solidedge-mcp-rs").join("help-cache");
    let cached: Vec<String> = fs::read_dir(&cache)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".lock"))
        .collect();
    assert_eq!(cached.len(), 1, "{cached:?}");
    assert!(cached[0].starts_with("help-"), "{cached:?}");

    // Again: the cache answers, the decompiler does not run.
    let ran = run_in(&args, &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.err.contains("using the decompiled help from the cache"), "{}", ran.err);
    assert!(ran.out.contains("Help pages read: 10 (skipped 0)\n"), "{}", ran.out);
    assert_eq!(calls.get(), 1);

    let ran = run_in(&["index", "stats", "--index", s(&index)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    assert!(out.contains("help_source: compiled\n"), "{out}");
    assert!(out.contains("sdk_parts: sesdk.chm, API_Samples, Sample_Programs\n"), "{out}");
    assert!(out.contains("sdk_missing: \n"), "{out}");
    assert!(out.contains(&format!("sdk_home: {h}\n")), "{out}");
    assert!(out.contains("  samples              5\n"), "{out}");
    assert!(!out.contains("Missing "), "{out}");
}

#[test]
fn a_failed_decompile_still_builds_and_says_why() {
    let p = Place::new("sdk-build-decompile-fails");
    let src = sources(&p.dir);
    sdk_home(&p.sdk(), true, true, false, false);
    let index = p.dir.join("index.db");
    let missing_tool = |_: &Path, _: &Path| -> Result<PathBuf, SdkError> {
        Err(SdkError::HelpToolMissing { path: PathBuf::from(r"C:\Example\hh.exe") })
    };
    let hooks = Hooks { decompile: &missing_tool, writable: None };
    let ran =
        run_in(&["index", "build", "--idl", s(&src.idl), "--index", s(&index)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    assert!(
        out.contains(
            "The compiled help file could not be decompiled: the Windows help tool is missing: \
             C:\\Example\\hh.exe. The Windows help tool hh.exe is missing; it is part of Windows \
             (HTML Help), so restore it and run `solidedge-mcp index build` again.\nHelp pages \
             were not added.\n"
        ),
        "{out}"
    );
    assert!(out.contains("SDK parts used: API_Samples\n"), "{out}");
    assert!(out.contains("SDK parts found but not indexed: sesdk.chm\n"), "{out}");
    assert!(out.contains("Help pages read: 0 (skipped 0)\n"), "{out}");
    assert!(out.contains("Samples: 2 files (left out 4)\n"), "{out}");
    assert!(index.is_file());
    let ran = run_in(&["index", "stats", "--index", s(&index)], &p.vars(), hooks);
    assert!(
        ran.out.contains("help_failure: The compiled help file could not be decompiled: "),
        "{}",
        ran.out
    );

    // A help file that changed meanwhile: the advice is to run again. With extracted help next
    // to it, that is used instead, and the report says so rather than "not added".
    fs::create_dir_all(p.sdk().join("chm_extract")).unwrap();
    fixture_help_into(&p.sdk().join("chm_extract"));
    let changed = |chm: &Path, _: &Path| -> Result<PathBuf, SdkError> {
        Err(SdkError::SourceChanged { path: chm.to_path_buf() })
    };
    let hooks = Hooks { decompile: &changed, writable: None };
    let ran =
        run_in(&["index", "build", "--idl", s(&src.idl), "--index", s(&index)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    assert!(
        out.contains(
            "The help file changed while it was read; run `solidedge-mcp index build` again.\n\
             The extracted help pages in the SDK home were used instead.\n"
        ),
        "{out}"
    );
    assert!(!out.contains("Help pages were not added"), "{out}");
    assert!(
        out.contains("SDK parts used: chm_extract (extracted help pages), API_Samples\n"),
        "{out}"
    );
    assert!(out.contains("Help pages read: 10 (skipped 0)\n"), "{out}");
    assert!(ran.err.contains("using the extracted help folder instead"), "{}", ran.err);
}

#[test]
fn sample_programs_alone_are_indexed() {
    let p = Place::new("sdk-build-programs-only");
    let src = sources(&p.dir);
    sdk_home(&p.sdk(), false, false, false, true);
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.err.is_empty(), "{}", ran.err);
    let out = &ran.out;
    let h = p.sdk().display().to_string();
    assert!(out.contains("SDK parts used: Sample_Programs\n"), "{out}");
    assert!(out.contains(&format!("{HELP_MISSING}{h}\\sesdk.chm.\n")), "{out}");
    assert!(out.contains(&format!("{API_MISSING}{h}\\API_Samples.\n")), "{out}");
    assert!(out.contains("Help pages read: 0 (skipped 0)\n"), "{out}");
    assert!(out.contains("Samples: 0 files (left out 0)\n"), "{out}");
    assert!(
        out.contains("Sample programs: 3 files: C# 1, C++ 1, Visual Basic 6 1 (left out 0)\n"),
        "{out}"
    );
    assert!(!out.contains("No help was added"), "{out}");
}

#[test]
fn the_per_user_folder_is_looked_at_after_the_installation() {
    let p = Place::new("sdk-build-user");
    let src = sources(&p.dir);
    sdk_home(&p.user_sdk(), false, true, false, false);
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let u = p.user_sdk().display().to_string();
    assert!(ran.out.contains(&format!("SDK home: {u} (the per-user SDK folder)\n")), "{}", ran.out);
    assert!(ran.out.contains(&format!("{HELP_MISSING}{u}\\sesdk.chm.\n")), "{}", ran.out);

    // An explicit path beats both; one that does not exist fails before anything is written.
    let typo = p.dir.join("no-such-sdk");
    let ran = run_in(
        &[
            "index",
            "build",
            "--idl",
            s(&src.idl),
            "--index",
            s(&p.dir.join("other.db")),
            "--sdk",
            s(&typo),
        ],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 1);
    assert!(ran.out.is_empty());
    assert!(
        ran.err.contains(&format!("the SDK path {} (from --sdk) does not exist", typo.display())),
        "{}",
        ran.err
    );
    assert!(!p.dir.join("other.db").exists());
}

#[test]
fn install_places_skips_replaces_and_refuses() {
    let p = Place::new("sdk-install");
    let downloads = p.dir.join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let sdk_zip = sdk_archive(&downloads.join("one.zip"));
    let programs_zip = programs_archive(&downloads.join("two.zip"));
    let writable = |_: &Path| true;
    let hooks = Hooks { decompile: &fixture_decompiler, writable: Some(&writable) };
    let args = ["sdk", "install", s(&sdk_zip), s(&programs_zip), "--install", s(&p.root)];
    let vars = &p.vars()[1..];
    let ran = run_in(&args, vars, hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let h = p.sdk().display().to_string();
    let expected = format!(
        "SDK home: {h} (the installation's SDK folder, created now)\n\
         {a}: the SDK archive\n  placed API_Samples\n  placed Advanced\n  placed sesdk.chm\n  \
         Left out (not SDK parts): Readme.txt\n\
         {b}: the sample-programs archive\n  placed Sample_Programs\n\
         Next step: run `solidedge-mcp index build --install \"{r}\"` to index the SDK (the \
         first build decompiles the help file, about a minute).\n",
        a = sdk_zip.display(),
        b = programs_zip.display(),
        r = p.root.display()
    );
    assert_eq!(ran.out, expected);
    assert!(ran.err.contains("checking and unpacking 2 source(s) into"), "{}", ran.err);
    assert_eq!(fs::read(p.sdk().join("sesdk.chm")).unwrap(), common::fake_chm());
    assert!(p.sdk().join("Sample_Programs").join("Gamma").join("main.cpp").is_file());

    // The status now finds every part.
    let ran = run_in(&["sdk", "status", "--install", s(&p.root)], vars, hooks);
    assert!(ran.out.contains("Found the sample programs: "), "{}", ran.out);
    assert!(!ran.out.contains("Missing "), "{}", ran.out);

    // Again: everything is there and kept.
    let ran = run_in(&args, vars, hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.contains(
            "  skipped sesdk.chm: already in the SDK home (use --replace to replace it)\n"
        ),
        "{}",
        ran.out
    );
    assert!(
        ran.out.ends_with("Nothing new was placed; the SDK home already had every part.\n"),
        "{}",
        ran.out
    );

    // With --replace the parts are replaced.
    let mut replace = args.to_vec();
    replace.push("--replace");
    let ran = run_in(&replace, vars, hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.contains("  replaced sesdk.chm\n"), "{}", ran.out);
    assert!(ran.out.contains("  replaced Sample_Programs\n"), "{}", ran.out);

    // Something that is not an SDK download fails the command; the good source still counts.
    let note = downloads.join("note.txt");
    fs::write(&note, "invented note").unwrap();
    let ran = run_in(
        &["sdk", "install", s(&note), s(&sdk_zip), "--install", s(&p.root), "--replace"],
        vars,
        hooks,
    );
    assert_eq!(ran.code, 1);
    assert!(
        ran.out.contains(&format!("{}: not recognised\n  failed: ", note.display())),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("is not a Solid Edge SDK source"), "{}", ran.out);
    assert!(
        ran.out.contains(
            "\n1 of 2 sources failed. Parts already placed remain, including those from the \
             other sources; fix the failed sources and run the install again to retry them \
             (parts already there are skipped).\n"
        ),
        "{}",
        ran.out
    );
}

#[test]
fn install_falls_back_to_the_per_user_folder_and_says_why() {
    let p = Place::new("sdk-install-fallback");
    let zip = sdk_archive(&p.dir.join("one.zip"));
    let not_writable = |_: &Path| false;
    let hooks = Hooks { decompile: &fixture_decompiler, writable: Some(&not_writable) };
    let ran = run_in(&["sdk", "install", s(&zip)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let u = p.user_sdk().display().to_string();
    assert!(
        ran.out.starts_with(&format!(
            "SDK home: {u} (the per-user SDK folder)\n\
             The per-user SDK folder is used because {r} is not writable (an installation under \
             Program Files needs administrator rights). `index build` finds the SDK there too. To \
             use the conventional <Solid Edge install>\\SDK instead, run `solidedge-mcp sdk \
             install` from an elevated (administrator) prompt.\n",
            r = p.root.display()
        )),
        "{}",
        ran.out
    );
    assert!(p.user_sdk().join("sesdk.chm").is_file());
    assert!(!p.sdk().exists());

    // `index build` then finds it there.
    let src = sources(&p.dir);
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"],
        &p.vars(),
        hooks,
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.contains(&format!("SDK home: {u} (the per-user SDK folder)\n")), "{}", ran.out);
    assert!(ran.out.contains("Samples: 1 files (left out 0)\n"), "{}", ran.out);

    // A home named with --sdk is used as is.
    let named = p.dir.join("my sdk");
    let ran = run_in(&["sdk", "install", s(&zip), "--sdk", s(&named)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.starts_with(&format!("SDK home: {} (named by --sdk)\n", named.display())),
        "{}",
        ran.out
    );
    assert!(named.join("API_Samples").is_dir());
}

#[test]
fn a_short_decompile_is_not_cached_and_the_build_says_so() {
    let p = Place::new("sdk-build-short");
    let src = sources(&p.dir);
    sdk_home(&p.sdk(), true, true, false, false);
    let index = p.dir.join("index.db");
    let calls = Cell::new(0u32);
    // Leaves out one page the help file lists, every time.
    let short = |chm: &Path, cache: &Path| -> Result<PathBuf, SdkError> {
        decompile_help_with(chm, cache, |_, out| {
            calls.set(calls.get() + 1);
            fixture_help_into(out);
            fs::remove_file(out.join("FixtureLib~Widget~Spin.html")).unwrap();
            Ok(())
        })
    };
    let hooks = Hooks { decompile: &short, writable: None };
    let args = ["index", "build", "--idl", s(&src.idl), "--index", s(&index)];
    let ran = run_in(&args, &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(calls.get(), 3, "tried once and retried twice");
    let chm = p.sdk().join("sesdk.chm");
    assert!(
        ran.out.contains(&format!(
            "The compiled help file could not be decompiled: decompiling {} wrote only 9 of the \
             10 pages it lists, also when tried again. Nothing was cached; run `solidedge-mcp \
             index build` again, and if it keeps failing, replace the help file with \
             `solidedge-mcp sdk install --replace <SDK archive>`.\nHelp pages were not added.\n",
            chm.display()
        )),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("SDK parts used: API_Samples\n"), "{}", ran.out);
    // Nothing cached: the next build decompiles again (and now completely).
    let cache = p.data.join("solidedge-mcp-rs").join("help-cache");
    let folders = fs::read_dir(&cache).unwrap().filter(|e| e.as_ref().unwrap().path().is_dir());
    assert_eq!(folders.count(), 0);
    let ran = run_in(&args, &p.vars(), support::hooks());
    assert!(ran.err.contains("the first run takes about a minute"), "{}", ran.err);
    assert!(ran.out.contains("Help pages read: 10 (skipped 0)\n"), "{}", ran.out);
    assert!(p.mask(&ran.out).is_ascii() && p.mask(&ran.err).is_ascii(), "{}{}", ran.out, ran.err);
}

#[test]
fn console_output_is_ascii() {
    let p = Place::new("sdk-ascii");
    let src = sources(&p.dir);
    sdk_home(&p.sdk(), true, true, false, true);
    let index = p.dir.join("index.db");
    for args in [
        vec!["sdk", "status"],
        vec!["index", "build", "--idl", s(&src.idl), "--index", s(&index)],
        vec!["index", "stats", "--index", s(&index)],
        vec!["sdk", "install", s(&p.dir.join("missing.zip"))],
        vec!["--help"],
    ] {
        let ran = run_in(&args, &p.vars(), hooks());
        assert!(p.mask(&ran.out).is_ascii(), "{args:?}: {}", ran.out);
        assert!(p.mask(&ran.err).is_ascii(), "{args:?}: {}", ran.err);
    }
}

#[test]
fn paths_are_masked_before_the_ascii_check() {
    let folder = Path::new("C:\\Users\\J\u{f6}rg\\scratch");
    let text = "SDK home: C:\\Users\\J\u{f6}rg\\scratch\\SDK (the per-user SDK folder)\n\
                Index: C:/Users/J\u{f6}rg/scratch/index.db\n";
    assert_eq!(
        mask_paths(text, &[folder]),
        "SDK home: <path>\\SDK (the per-user SDK folder)\nIndex: <path>/index.db\n"
    );
    // The tool's own words are not masked: a non-ASCII word still fails the check.
    assert!(!mask_paths("Time: 250 \u{b5}s", &[folder]).is_ascii());
}

#[test]
fn an_extracted_help_folder_without_contents_is_indexed() {
    let p = Place::new("sdk-pages-only");
    let src = sources(&p.dir);
    let pages = p.dir.join("pages");
    fs::create_dir_all(&pages).unwrap();
    fixture_help_into(&pages);
    fs::remove_file(pages.join("toc.hhc")).unwrap();
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "--sdk", s(&pages), "-q"],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.contains("SDK parts used: chm_extract (extracted help pages)\n"),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("Help pages read: 10 (skipped 0)\n"), "{}", ran.out);
    assert!(ran.out.contains("Table of contents: none found (no .hhc file)\n"), "{}", ran.out);
}

#[test]
fn an_explicit_folder_of_topic_pages_next_to_the_api_samples_is_indexed_with_its_pages() {
    let p = Place::new("sdk-explicit-topics");
    let src = sources(&p.dir);
    let home = p.dir.join("named sdk");
    sdk_home(&home, false, true, false, false);
    for (name, title) in [
        ("Intro.html", "Intro"),
        ("Getting_Started.html", "Getting started"),
        ("Wobble_Guide.htm", "Wobble guide"),
    ] {
        common::put(
            &home,
            name,
            format!("<html><head><title>{title}</title></head><body><p>Invented {title} text.</p></body></html>").as_bytes(),
        );
    }
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "--sdk", s(&home), "-q"],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    assert!(
        out.contains("SDK parts used: chm_extract (extracted help pages), API_Samples\n"),
        "{out}"
    );
    assert!(out.contains("Help pages read: 3 (skipped 0)\n"), "{out}");
    assert!(out.contains("Samples: 2 files (left out 4)\n"), "{out}");

    // sdk status with the same --sdk shows the pages too.
    let ran = run_in(&["sdk", "status", "--sdk", s(&home)], &p.vars(), hooks());
    assert!(
        ran.out.contains(&format!("Found decompiled help pages: {}\n", home.display())),
        "{}",
        ran.out
    );
}

#[test]
fn a_help_file_named_explicitly_does_not_make_its_folders_pages_help() {
    let p = Place::new("sdk-explicit-chm-topics");
    let src = sources(&p.dir);
    let home = p.dir.join("named sdk");
    sdk_home(&home, true, true, false, false);
    for name in ["Intro.html", "Getting_Started.html", "Wobble_Guide.htm"] {
        common::put(&home, name, b"<html><head><title>Invented</title></head></html>");
    }
    let missing_tool = |_: &Path, _: &Path| -> Result<PathBuf, SdkError> {
        Err(SdkError::HelpToolMissing { path: PathBuf::from(r"C:\Example\hh.exe") })
    };
    let failing = Hooks { decompile: &missing_tool, writable: None };
    let build = |sdk: &Path, index: &Path| {
        run_in(
            &["index", "build", "--idl", s(&src.idl), "--index", s(index), "--sdk", s(sdk)],
            &p.vars(),
            failing,
        )
    };

    // The help file named: it cannot be decompiled, and the pages next to it are not taken for
    // the help; the build still succeeds and says why.
    let ran = build(&home.join("sesdk.chm"), &p.dir.join("file.db"));
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    assert!(
        out.contains(
            "The compiled help file could not be decompiled: the Windows help tool is missing: \
             C:\\Example\\hh.exe. The Windows help tool hh.exe is missing; it is part of Windows \
             (HTML Help), so restore it and run `solidedge-mcp index build` again.\nHelp pages \
             were not added.\n"
        ),
        "{out}"
    );
    assert!(out.contains("SDK parts used: API_Samples\n"), "{out}");
    assert!(out.contains("Help pages read: 0 (skipped 0)\n"), "{out}");

    // The folder named: its pages are the help, used when the help file fails.
    let ran = build(&home, &p.dir.join("folder.db"));
    assert_eq!(ran.code, 0, "{}", ran.err);
    let out = &ran.out;
    assert!(
        out.contains("SDK parts used: chm_extract (extracted help pages), API_Samples\n"),
        "{out}"
    );
    assert!(out.contains("Help pages read: 3 (skipped 0)\n"), "{out}");
}

#[test]
fn the_per_user_sdk_is_found_after_the_readme_only_installation_folder() {
    let p = Place::new("sdk-readme-only");
    // What Solid Edge creates: an SDK folder holding only a readme, not writable.
    fs::create_dir_all(p.sdk()).unwrap();
    fs::write(p.sdk().join("Readme.txt"), "invented readme").unwrap();
    let zip = common::sdk_archive(&p.dir.join("one.zip"));
    let not_writable = |_: &Path| false;
    let hooks = Hooks { decompile: &fixture_decompiler, writable: Some(&not_writable) };
    let ran = run_in(&["sdk", "install", s(&zip)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let u = p.user_sdk().display().to_string();
    assert!(
        ran.out.starts_with(&format!("SDK home: {u} (the per-user SDK folder)\n")),
        "{}",
        ran.out
    );

    // The documented next steps, with no override, find the per-user SDK.
    let ran = run_in(&["sdk", "status"], &p.vars(), hooks);
    assert!(
        ran.out.starts_with(&format!("SDK home: {u} (the per-user SDK folder)\n")),
        "{}",
        ran.out
    );
    let src = sources(&p.dir);
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"],
        &p.vars(),
        hooks,
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.contains(&format!("SDK home: {u} (the per-user SDK folder)\n")), "{}", ran.out);

    // Once the installation's folder holds a part, it wins and the status says the per-user SDK
    // is ignored.
    fs::create_dir_all(p.sdk().join("Advanced")).unwrap();
    let ran = run_in(&["sdk", "status"], &p.vars(), hooks);
    let h = p.sdk().display().to_string();
    assert!(
        ran.out.starts_with(&format!("SDK home: {h} (the installation's SDK folder)\n")),
        "{}",
        ran.out
    );
    assert!(
        ran.out.contains(&format!(
            "A per-user SDK at {u} also holds parts; it is ignored because the installation's \
             SDK folder comes first. Move its parts into the installation's SDK folder, or \
             remove it.\n"
        )),
        "{}",
        ran.out
    );
}

#[test]
fn install_needs_a_folder_not_a_file() {
    let p = Place::new("sdk-install-file-target");
    let zip = common::sdk_archive(&p.dir.join("one.zip"));
    let chm = p.dir.join("elsewhere").join("sesdk.chm");
    common::put(&p.dir.join("elsewhere"), "sesdk.chm", &common::fake_chm());
    let ran = run_in(&["sdk", "install", s(&zip), "--sdk", s(&chm)], &p.vars(), hooks());
    assert_eq!(ran.code, 1);
    assert!(ran.out.is_empty(), "{}", ran.out);
    assert_eq!(
        ran.err,
        format!(
            "solidedge-mcp: --sdk names the file {}, but installing needs the SDK folder: name \
             the folder the SDK goes into\n",
            chm.display()
        )
    );
    let mut vars = p.vars();
    vars.push(("SE_MCP_SDK", chm.as_path()));
    let ran = run_in(&["sdk", "install", s(&zip)], &vars, hooks());
    assert_eq!(ran.code, 1);
    assert!(
        ran.err.contains(", or unset SE_MCP_SDK to use the installation's SDK folder"),
        "{}",
        ran.err
    );
    // Nothing was written next to the named file.
    assert!(!p.dir.join("elsewhere").join("API_Samples").exists());
    // The same setting stays valid for status and build.
    let ran = run_in(&["sdk", "status"], &vars, hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.contains("Found the SDK help file: "), "{}", ran.out);
}

#[test]
fn install_into_a_writable_installation_needs_no_data_folder() {
    let p = Place::new("sdk-install-no-data");
    let zip = common::sdk_archive(&p.dir.join("one.zip"));
    let writable = |_: &Path| true;
    let hooks = Hooks { decompile: &fixture_decompiler, writable: Some(&writable) };
    // No LOCALAPPDATA at all.
    let ran = run_in(&["sdk", "install", s(&zip), "--install", s(&p.root)], &[], hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.starts_with(&format!(
            "SDK home: {} (the installation's SDK folder, created now)\n",
            p.sdk().display()
        )),
        "{}",
        ran.out
    );
    // Not writable: the per-user folder is needed and unknown, so that is the error.
    let not_writable = |_: &Path| false;
    let hooks = Hooks { decompile: &fixture_decompiler, writable: Some(&not_writable) };
    let ran = run_in(&["sdk", "install", s(&zip), "--install", s(&p.root)], &[], hooks);
    assert_eq!(ran.code, 1);
    assert_eq!(
        ran.err,
        format!(
            "solidedge-mcp: The SDK cannot go into the installation ({} is not writable), and \
             the per-user folder is unknown because LOCALAPPDATA is not set. Name a folder with \
             --sdk (or SE_MCP_SDK), or run with LOCALAPPDATA set.\n",
            p.sdk().display()
        )
    );
}

#[test]
fn an_unreadable_contents_file_never_blocks_the_index() {
    let p = Place::new("sdk-bad-contents");
    let src = sources(&p.dir);
    sdk_home(&p.sdk(), false, true, false, false);
    let pages = p.sdk().join("chm_extract");
    fs::create_dir_all(&pages).unwrap();
    fixture_help_into(&pages);
    // One byte over the 64 MiB cap on contents files (a sparse file: nothing is written).
    let toc = pages.join("toc.hhc");
    fs::File::options().write(true).open(&toc).unwrap().set_len(64 * 1024 * 1024 + 1).unwrap();
    let index = p.dir.join("index.db");
    let args = ["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"];
    for _ in 0..2 {
        let ran = run_in(&args, &p.vars(), hooks());
        assert_eq!(ran.code, 0, "{}", ran.err);
        let why = format!(
            "The table of contents was left out: {} is 67108865 bytes, over the 67108864-byte \
             cap. Pages and samples were indexed.",
            toc.display()
        );
        assert!(ran.out.contains(&format!("{why}\n")), "{}", ran.out);
        assert!(ran.out.contains("Help pages read: 10 (skipped 0)\n"), "{}", ran.out);
        assert!(ran.out.contains("Samples: 2 files (left out 4)\n"), "{}", ran.out);
        let ran = run_in(&["index", "stats", "--index", s(&index)], &p.vars(), hooks());
        assert!(ran.out.contains(&format!("help_contents_failure: {why}\n")), "{}", ran.out);
        assert!(ran.out.contains("  toc                  0\n"), "{}", ran.out);
    }
}

#[test]
fn index_stats_repeats_where_the_missing_sdk_belongs() {
    let p = Place::new("sdk-stats-none");
    let src = sources(&p.dir);
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let r = p.root.display().to_string();
    let expected = format!(
        "{HELP_MISSING}{r}\\SDK\\sesdk.chm.\n\
         {API_MISSING}{r}\\SDK\\API_Samples.\n\
         {ADVANCED_MISSING}{r}\\SDK\\Advanced.\n\
         {PROGRAMS_MISSING}{r}\\SDK\\Sample_Programs.\n"
    );
    assert!(ran.out.contains(&expected), "{}", ran.out);
    let ran = run_in(&["index", "stats", "--index", s(&index)], &p.vars(), hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.contains(&format!("sdk_destination: {r}\\SDK\n")), "{}", ran.out);
    assert!(
        ran.out.contains("sdk_missing: sesdk.chm, API_Samples, Advanced, Sample_Programs\n"),
        "{}",
        ran.out
    );
    assert!(!ran.out.contains("sdk_home:"), "{}", ran.out);
    assert!(ran.out.ends_with(&expected), "{}", ran.out);
}

#[test]
fn a_home_that_cannot_be_locked_is_reported() {
    let p = Place::new("sdk-install-lock");
    let zip = common::sdk_archive(&p.dir.join("one.zip"));
    let home = p.dir.join("home");
    fs::create_dir_all(home.join(".se-mcp-install.lock")).unwrap();
    let ran = run_in(&["sdk", "install", s(&zip), "--sdk", s(&home)], &p.vars(), hooks());
    assert_eq!(ran.code, 1);
    let lock = home.join(".se-mcp-install.lock");
    assert!(
        ran.out.contains(&format!(
            "The SDK home could not be used: cannot lock the SDK home with {}: ",
            lock.display()
        )),
        "{}",
        ran.out
    );
    assert!(ran.out.contains(". Nothing was installed.\n"), "{}", ran.out);
    assert!(!ran.out.contains("Nothing new was placed"), "{}", ran.out);
}

#[test]
fn a_readme_page_in_the_sdk_home_does_not_hide_the_extracted_help() {
    let p = Place::new("sdk-readme-page");
    let src = sources(&p.dir);
    fs::create_dir_all(p.sdk().join("chm_extract")).unwrap();
    fs::write(p.sdk().join("Readme.html"), "<html>invented readme</html>").unwrap();
    fixture_help_into(&p.sdk().join("chm_extract"));
    let index = p.dir.join("index.db");
    let ran = run_in(
        &["index", "build", "--idl", s(&src.idl), "--index", s(&index), "-q"],
        &p.vars(),
        hooks(),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.contains("SDK parts used: chm_extract (extracted help pages)\n"),
        "{}",
        ran.out
    );
    assert!(ran.out.contains("Help pages read: 10 (skipped 0)\n"), "{}", ran.out);
}

#[test]
fn a_fallback_install_hidden_by_the_installation_sdk_says_how_to_build() {
    let p = Place::new("sdk-install-shadowed");
    // The installation's SDK folder holds one part and is not writable.
    fs::create_dir_all(p.sdk().join("Advanced")).unwrap();
    let zip = sdk_archive(&p.dir.join("one.zip"));
    let not_writable = |_: &Path| false;
    let hooks = Hooks { decompile: &fixture_decompiler, writable: Some(&not_writable) };
    let ran = run_in(&["sdk", "install", s(&zip)], &p.vars(), hooks);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let u = p.user_sdk().display().to_string();
    assert!(
        ran.out.starts_with(&format!(
            "SDK home: {u} (the per-user SDK folder)\n\
             The per-user SDK folder is used because {r} is not writable (an installation under \
             Program Files needs administrator rights). That folder already holds part of the \
             SDK, and `index build` looks there first, so it does not find these parts by \
             itself: run `solidedge-mcp index build --sdk \"{u}\"` (or set SE_MCP_SDK to it). To \
             use the conventional <Solid Edge install>\\SDK instead, run `solidedge-mcp sdk \
             install` from an elevated (administrator) prompt.\n",
            r = p.sdk().display()
        )),
        "{}",
        ran.out
    );
    assert!(
        ran.out.ends_with(&format!(
            "Next step: run `solidedge-mcp index build --sdk \"{u}\"` to index the SDK (the \
             first build decompiles the help file, about a minute).\n"
        )),
        "{}",
        ran.out
    );

    // The MCP tool words its result with the same function.
    let home = p.dir.join("tool-home");
    let target = sdk::InstallTarget::Chosen {
        choice: se_index::sdk::HomeChoice {
            path: home.clone(),
            reason: se_index::sdk::HomeReason::InstallNotWritable { tested: p.sdk() },
        },
        install_root: None,
        install_origin: solidedge_mcp::paths::Origin::Default,
    };
    let outcome = sdk::install(std::slice::from_ref(&zip), &target, false, "`replace: true`");
    assert!(outcome.ok);
    let last = outcome.lines.last().unwrap();
    assert_eq!(
        *last,
        format!(
            "Next step: run `solidedge-mcp index build --sdk \"{}\"` to index the SDK (the \
             first build decompiles the help file, about a minute).",
            home.display()
        )
    );
    // Without a part in the installation's folder, the plain message stays.
    let plain = sdk::InstallTarget::Chosen {
        choice: se_index::sdk::HomeChoice {
            path: p.dir.join("plain-home"),
            reason: se_index::sdk::HomeReason::InstallNotWritable { tested: p.dir.join("empty") },
        },
        install_root: None,
        install_origin: solidedge_mcp::paths::Origin::Default,
    };
    let outcome = sdk::install(std::slice::from_ref(&zip), &plain, false, "`replace: true`");
    assert!(outcome.lines[1].contains("`index build` finds the SDK there too."));
    assert!(
        outcome.lines.last().unwrap().starts_with("Next step: run `solidedge-mcp index build` ")
    );
}

/// Helpers for suggested commands, in a `cfg(test)` module so the test-only lint allowances apply.
#[cfg(test)]
mod commands {
    use super::*;

    /// The arguments of the first backticked `solidedge-mcp ...` command in `line`, split by
    /// [`windows_split`].
    pub(crate) fn suggested_args(line: &str) -> Vec<String> {
        all_suggested(line).remove(0)
    }

    /// The arguments of every backticked `solidedge-mcp ...` command in `line`, in order, split by
    /// [`windows_split`], the program name dropped and the `<archive or folder>...` placeholder
    /// replaced by `a.zip`.
    pub(crate) fn all_suggested(line: &str) -> Vec<Vec<String>> {
        line.split('`')
            .filter(|c| c.starts_with("solidedge-mcp "))
            .map(|c| {
                let mut args = windows_split(&c.replace("<archive or folder>...", "a.zip"));
                assert_eq!(args.remove(0), "solidedge-mcp");
                args
            })
            .collect()
    }

    /// Split a command line the way Windows programs do (the Microsoft C runtime and
    /// `CommandLineToArgvW`): spaces and tabs separate arguments outside double quotes; `2n`
    /// backslashes before a `"` give `n` backslashes and the quote opens or closes quoting;
    /// `2n + 1` backslashes before a `"` give `n` backslashes and a literal `"`; inside quotes
    /// `""` gives a literal `"`; other backslashes are literal.
    pub(crate) fn windows_split(command: &str) -> Vec<String> {
        let (mut args, mut current, mut quoted, mut started) =
            (Vec::new(), String::new(), false, false);
        let mut chars = command.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    let mut count: usize = 1;
                    while chars.peek() == Some(&'\\') {
                        chars.next();
                        count = count.saturating_add(1_usize);
                    }
                    started = true;
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        current.push_str(&"\\".repeat(count / 2));
                        if count % 2 == 1 {
                            current.push('"');
                        } else {
                            quoted = !quoted;
                        }
                    } else {
                        current.push_str(&"\\".repeat(count));
                    }
                }
                '"' if quoted && chars.peek() == Some(&'"') => {
                    chars.next();
                    current.push('"');
                }
                '"' => {
                    quoted = !quoted;
                    started = true;
                }
                ' ' | '\t' if !quoted => {
                    if started {
                        args.push(std::mem::take(&mut current));
                        started = false;
                    }
                }
                _ => {
                    current.push(c);
                    started = true;
                }
            }
        }
        if started {
            args.push(current);
        }
        args
    }

    /// What the real parser makes of `args`, when it is `sdk install`.
    pub(crate) fn parsed_install(args: &[String]) -> Option<solidedge_mcp::cli::InstallArgs> {
        let os: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        match solidedge_mcp::cli::parse(os) {
            Ok(solidedge_mcp::cli::Command::SdkInstall(i)) => Some(i),
            _ => None,
        }
    }

    /// What the real parser makes of `args`, when it is `index build`.
    pub(crate) fn parsed_build(args: &[String]) -> Option<solidedge_mcp::cli::BuildArgs> {
        let os: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        match solidedge_mcp::cli::parse(os) {
            Ok(solidedge_mcp::cli::Command::Build(b)) => Some(b),
            _ => None,
        }
    }

    /// Whether the real parser takes `args` as `index build --sdk <home>` (and nothing else).
    pub(crate) fn parses_as_build_with(args: &[String], home: &Path) -> bool {
        parsed_build(args).is_some_and(|b| b.sdk.as_deref() == Some(home) && b.install.is_none())
    }

    /// Whether the real parser takes `args` as `index build --install <root>` (and nothing else).
    pub(crate) fn parses_as_build_from(args: &[String], root: &Path) -> bool {
        parsed_build(args).is_some_and(|b| b.install.as_deref() == Some(root) && b.sdk.is_none())
    }

    /// The flag form after `(or ` in a "still set" suggestion.
    pub(crate) fn alternative(line: &str) -> &str {
        &line[line.find("(or ").unwrap()..]
    }
}

use commands::{
    all_suggested, alternative, parsed_build, parsed_install, parses_as_build_from,
    parses_as_build_with, suggested_args, windows_split,
};

#[test]
fn the_splitter_follows_the_windows_rules() {
    let split = windows_split;
    assert_eq!(split(r#"a "b c" d"#), ["a", "b c", "d"]);
    assert_eq!(split(r#""C:\SE\\""#), [r"C:\SE\"]);
    assert_eq!(split(r#""C:\SE\""#), [r#"C:\SE""#]);
    assert_eq!(split(r"C:\a\b"), [r"C:\a\b"]);
    assert_eq!(split(r#""a""b""#), [r#"a"b"#]);
    assert_eq!(split(r#""""#), [""]);
}

#[test]
fn quoted_paths_keep_a_trailing_backslash() {
    use solidedge_mcp::paths::Origin;
    use solidedge_mcp::sdk::{Selection, Suggested, suggested};
    let cases: [(&str, &str); 4] = [
        (r"C:\SE\", r#""C:\SE\\""#),
        (r"C:\SE\\", r#""C:\SE\\\\""#),
        (r"C:\", r#""C:\\""#),
        (r"C:\My SE\Root", r#""C:\My SE\Root""#),
    ];
    for (path, quoted) in cases {
        let path = Path::new(path);
        assert_eq!(sdk::quoted(path), quoted);
        // --install, from the flag.
        let from_flag = Selection::Lookup { root: Some(path), origin: Origin::Flag };
        let line = sdk::build_command(from_flag);
        assert_eq!(line, format!("`solidedge-mcp index build --install {quoted}`"));
        let args = suggested_args(&line);
        assert_eq!(args, ["index", "build", "--install", path.to_str().unwrap()]);
        assert_eq!(parsed_build(&args).unwrap().install.as_deref(), Some(path));
        // --sdk, and the flag form after SE_MCP_SDK.
        let line = sdk::build_command(Selection::Named { path, label: "--sdk" });
        assert_eq!(line, format!("`solidedge-mcp index build --sdk {quoted}`"));
        assert_eq!(parsed_build(&suggested_args(&line)).unwrap().sdk.as_deref(), Some(path));
        let line = sdk::build_command(Selection::Named { path, label: "SE_MCP_SDK" });
        assert_eq!(
            line,
            format!(
                "`solidedge-mcp index build` with SE_MCP_SDK still set (or `solidedge-mcp index \
                 build --sdk {quoted}`)"
            )
        );
        assert_eq!(parsed_build(&all_suggested(&line)[1]).unwrap().sdk.as_deref(), Some(path));
        // The install suggestion quotes the same way.
        let line = suggested(Suggested::Install, from_flag, true);
        assert_eq!(
            line,
            format!("`solidedge-mcp sdk install <archive or folder>... --install {quoted}`")
        );
        let install = parsed_install(&suggested_args(&line)).unwrap();
        assert_eq!(install.install.as_deref(), Some(path));
        assert_eq!(install.sources, [PathBuf::from("a.zip")]);
    }
}

#[test]
fn the_suggested_install_and_build_select_the_same_sdk_home() {
    let p = Place::new("sdk status same home");
    // --install, no SDK there: both commands carry --install.
    let root = p.dir.join("other install");
    fs::create_dir_all(root.join("Program")).unwrap();
    let data = [("LOCALAPPDATA", p.data.as_path())];
    let ran = run_in(&["sdk", "status", "--install", s(&root)], &data, hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let r = root.display();
    let last = ran.out.lines().last().unwrap();
    assert!(
        last.contains(&format!(
            "then run `solidedge-mcp sdk install <archive or folder>... --install \"{r}\"`, \
             naming the downloaded archives, or extract them into the layout above by hand. Then \
             run `solidedge-mcp index build --install \"{r}\"`."
        )),
        "{last}"
    );
    let commands = all_suggested(last);
    assert_eq!(commands.len(), 2);
    assert_eq!(parsed_install(&commands[0]).unwrap().install.as_deref(), Some(root.as_path()));
    assert!(parses_as_build_from(&commands[1], &root));

    // SE_MCP_INSTALL: the still-set wording, and the flag forms name the same root.
    let ran = run_in(&["sdk", "status"], &p.vars(), hooks());
    let last = ran.out.lines().last().unwrap();
    let commands = all_suggested(last);
    assert_eq!(commands.len(), 4, "{last}");
    assert_eq!(commands[0], ["sdk", "install", "a.zip"]);
    assert_eq!(parsed_install(&commands[1]).unwrap().install.as_deref(), Some(p.root.as_path()));
    assert_eq!(commands[2], ["index", "build"]);
    assert!(parses_as_build_from(&commands[3], &p.root));

    // --sdk, a partial home: both commands carry --sdk.
    let home = p.dir.join("my sdk");
    sdk_home(&home, false, true, false, false);
    let ran = run_in(&["sdk", "status", "--sdk", s(&home)], &p.vars(), hooks());
    let h = home.display();
    let last = ran.out.lines().last().unwrap();
    assert_eq!(
        last,
        format!(
            "Next step: add the missing parts with `solidedge-mcp sdk install <archive or \
             folder>... --sdk \"{h}\"` (the SDK download or the sample-programs download), then \
             run `solidedge-mcp index build --sdk \"{h}\"`. What is there is already indexed by \
             the same command."
        )
    );
    let commands = all_suggested(last);
    assert_eq!(parsed_install(&commands[0]).unwrap().sdk.as_deref(), Some(home.as_path()));
    assert!(parses_as_build_with(&commands[1], &home));

    // A help file named as the home: the install names its folder (installing needs a folder).
    let chm = home.join("sesdk.chm");
    fs::write(&chm, common::fake_chm()).unwrap();
    let ran = run_in(&["sdk", "status", "--sdk", s(&chm)], &p.vars(), hooks());
    let commands = all_suggested(ran.out.lines().last().unwrap());
    assert_eq!(parsed_install(&commands[0]).unwrap().sdk.as_deref(), Some(home.as_path()));
    assert!(parses_as_build_with(&commands[1], &chm));
}

#[test]
fn the_next_step_after_an_install_finds_the_home() {
    // A scratch path with a space, as under a Windows user name with a space.
    let p = Place::new("sdk next step");
    let zip = sdk_archive(&p.dir.join("one.zip"));
    let tail = "to index the SDK (the first build decompiles the help file, about a minute).\n";

    // 1. Named by --sdk: the flag form, the path quoted.
    let home = p.dir.join("my home");
    let ran = run_in(&["sdk", "install", s(&zip), "--sdk", s(&home)], &p.vars(), hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let h = home.display();
    assert!(
        ran.out
            .ends_with(&format!("Next step: run `solidedge-mcp index build --sdk \"{h}\"` {tail}")),
        "{}",
        ran.out
    );
    let args = suggested_args(ran.out.lines().last().unwrap());
    assert_eq!(args, ["index", "build", "--sdk", &h.to_string()]);
    assert!(parses_as_build_with(&args, &home));

    // 2. Named by SE_MCP_SDK: the bare command only while it stays set, or the flag form.
    let env_home = p.dir.join("env home");
    fs::create_dir_all(&env_home).unwrap();
    let mut vars = p.vars();
    vars.push(("SE_MCP_SDK", env_home.as_path()));
    let ran = run_in(&["sdk", "install", s(&zip)], &vars, hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let e = env_home.display();
    assert!(
        ran.out.ends_with(&format!(
            "Next step: run `solidedge-mcp index build` with SE_MCP_SDK still set (or \
             `solidedge-mcp index build --sdk \"{e}\"`) {tail}"
        )),
        "{}",
        ran.out
    );
    let last = ran.out.lines().last().unwrap();
    let args = suggested_args(alternative(last));
    assert!(parses_as_build_with(&args, &env_home));

    // 3. A home the default lookup finds from SE_MCP_INSTALL: the bare command only while it
    // stays set, or the --install form.
    let writable = |_: &Path| true;
    let hooks_w = Hooks { decompile: &fixture_decompiler, writable: Some(&writable) };
    let ran = run_in(&["sdk", "install", s(&zip)], &p.vars(), hooks_w);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let r = p.root.display();
    assert!(
        ran.out.ends_with(&format!(
            "Next step: run `solidedge-mcp index build` with SE_MCP_INSTALL still set (or \
             `solidedge-mcp index build --install \"{r}\"`) {tail}"
        )),
        "{}",
        ran.out
    );
    let last = ran.out.lines().last().unwrap();
    assert!(parses_as_build_from(&suggested_args(alternative(last)), &p.root));

    // 3b. From --install (no --sdk): the --install form, quoted, so the build does not pick
    // another installation from SE_MCP_INSTALL or the registry.
    let other = p.dir.join("other install");
    fs::create_dir_all(other.join("Program")).unwrap();
    let ran = run_in(&["sdk", "install", s(&zip), "--install", s(&other)], &p.vars(), hooks_w);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let o = other.display();
    assert!(
        ran.out.ends_with(&format!(
            "Next step: run `solidedge-mcp index build --install \"{o}\"` {tail}"
        )),
        "{}",
        ran.out
    );
    let args = suggested_args(ran.out.lines().last().unwrap());
    assert_eq!(args, ["index", "build", "--install", &o.to_string()]);
    assert!(parses_as_build_from(&args, &other));
    assert!(other.join("SDK").join("sesdk.chm").is_file());

    // 4. A fallback hidden by the installation's SDK folder: the flag form, quoted.
    let q = Place::new("sdk next step shadowed");
    fs::create_dir_all(q.sdk().join("Advanced")).unwrap();
    let not_writable = |_: &Path| false;
    let hooks_n = Hooks { decompile: &fixture_decompiler, writable: Some(&not_writable) };
    let ran = run_in(&["sdk", "install", s(&zip)], &q.vars(), hooks_n);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let u = q.user_sdk();
    assert!(u.display().to_string().contains(' '));
    assert!(
        ran.out.ends_with(&format!(
            "Next step: run `solidedge-mcp index build --sdk \"{}\"` {tail}",
            u.display()
        )),
        "{}",
        ran.out
    );
    assert!(parses_as_build_with(&suggested_args(ran.out.lines().last().unwrap()), &u));
    // The explanation's command too.
    let why = ran.out.lines().nth(1).unwrap();
    assert!(parses_as_build_with(&suggested_args(why), &u));
}

#[test]
fn the_next_step_of_sdk_status_keeps_the_settings_that_found_the_home() {
    // A scratch path with a space, as under a Windows user name with a space.
    let p = Place::new("sdk status next step");
    let home = p.dir.join("my sdk");
    sdk_home(&home, true, true, true, true);
    let tail = "to index it (the first build decompiles the help file, about a minute).";

    // --sdk: the flag form, quoted, fed back through the real parser.
    let ran = run_in(&["sdk", "status", "--sdk", s(&home)], &p.vars(), hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let h = home.display();
    let last = ran.out.lines().last().unwrap();
    assert_eq!(last, format!("Next step: run `solidedge-mcp index build --sdk \"{h}\"` {tail}"));
    let args = suggested_args(last);
    assert_eq!(args, ["index", "build", "--sdk", &h.to_string()]);
    assert!(parses_as_build_with(&args, &home));

    // SE_MCP_SDK: the bare command only while it stays set, or the flag form.
    let mut vars = p.vars();
    vars.push(("SE_MCP_SDK", home.as_path()));
    let ran = run_in(&["sdk", "status"], &vars, hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let last = ran.out.lines().last().unwrap();
    assert_eq!(
        last,
        format!(
            "Next step: run `solidedge-mcp index build` with SE_MCP_SDK still set (or \
             `solidedge-mcp index build --sdk \"{h}\"`) {tail}"
        )
    );
    assert!(parses_as_build_with(&suggested_args(alternative(last)), &home));

    // --install (no --sdk): the --install form, quoted.
    let root = p.dir.join("other install");
    sdk_home(&root.join("SDK"), true, true, true, true);
    let ran = run_in(&["sdk", "status", "--install", s(&root)], &p.vars(), hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    let r = root.display();
    let last = ran.out.lines().last().unwrap();
    assert_eq!(
        last,
        format!("Next step: run `solidedge-mcp index build --install \"{r}\"` {tail}")
    );
    let args = suggested_args(last);
    assert_eq!(args, ["index", "build", "--install", &r.to_string()]);
    assert!(parses_as_build_from(&args, &root));

    // Neither named: the registry would be asked (none here), so the bare command.
    let data = [("LOCALAPPDATA", p.data.as_path())];
    let ran = run_in(&["sdk", "status"], &data, hooks());
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out.ends_with("Then run `solidedge-mcp index build`.\n"), "{}", ran.out);
}
