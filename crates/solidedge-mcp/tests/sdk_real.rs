// SPDX-License-Identifier: MIT OR Apache-2.0
//! The SDK wiring against the real Solid Edge installation on this machine: a full `index build`
//! that finds `<install root>\SDK` by itself, decompiles the help file into a scratch help cache
//! and indexes the samples and sample programs; a second build on the warm cache; every tool once
//! (the install tool into a scratch home); and `sdk install` of the two real downloads into a
//! scratch home. Ignored by default: Solid Edge and its SDK are Siemens-owned and never part of
//! the repository. Nothing is written into the installation; only counts, sizes and timings are
//! printed, never names or text from the SDK.
//!
//! ```powershell
//! $env:SE_MCP_INSTALL = "<install root>"
//! $env:SE_MCP_SDK_ARCHIVES = "<folder with the two downloads>"
//! cargo test --release -p solidedge-mcp --test sdk_real -- --ignored --nocapture
//! ```

mod common;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use se_index::db::{HitKind, Index, SearchFilters};
use se_index::sdk::{SdkHome, SdkSource};
use serde_json::{Value, json};
use solidedge_mcp::cli::{self, Command, Hooks, run_with};
use solidedge_mcp::index_build::{self, BuildPlan, BuildSummary, FoundSdk, human_size};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::output::Console;
use solidedge_mcp::paths::FixedEnv;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A folder named by an environment variable, made absolute once, so a relative setting
    /// still gives the tools absolute paths.
    pub(crate) fn env_dir(name: &str) -> PathBuf {
        let path = std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_else(|| panic!("set {name}; see the comment at the top of this file"));
        assert!(path.is_dir(), "{name} is not a folder: {}", path.display());
        std::path::absolute(&path).unwrap()
    }

    /// The two downloaded archives (all zips in the folder).
    pub(crate) fn archives() -> Vec<PathBuf> {
        let mut zips: Vec<PathBuf> = fs::read_dir(env_dir("SE_MCP_SDK_ARCHIVES"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
            .filter(|p| {
                matches!(
                    se_index::sdk::identify_source(p),
                    se_index::sdk::SourceKind::SdkArchive
                        | se_index::sdk::SourceKind::SampleProgramsArchive
                )
            })
            .collect();
        zips.sort();
        assert_eq!(zips.len(), 2, "expected the SDK and the sample-programs downloads");
        zips
    }

    /// Plan the build through the same planner `index build` uses, with an isolated environment
    /// (only `LOCALAPPDATA` and `SE_MCP_HELP_CACHE`, pointing into `dir`), and check it found
    /// the installation's SDK folder by itself.
    pub(crate) fn plan(root: &Path, dir: &Path) -> BuildPlan {
        let data = dir.join("data").display().to_string();
        let cache = dir.join("help cache").display().to_string();
        let vars = [("LOCALAPPDATA", data.as_str()), ("SE_MCP_HELP_CACHE", cache.as_str())];
        let env = FixedEnv(&vars);
        let index = dir.join("index.db");
        let args: Vec<OsString> = vec![
            "index".into(),
            "build".into(),
            "--install".into(),
            root.into(),
            "--index".into(),
            index.into(),
        ];
        let Command::Build(build) = cli::parse(args).unwrap() else {
            panic!("not a build command");
        };
        let plan = cli::plan_build(&build, &env).unwrap();
        match &plan.sdk.found {
            FoundSdk::Home { status, source } => {
                assert_eq!(*source, SdkSource::InstallRoot);
                assert_eq!(status.home, root.join("SDK"));
            }
            FoundSdk::None { tried } => panic!("no SDK found; tried {tried:?}"),
        }
        assert_eq!(plan.sdk.help_cache, Some(dir.join("help cache")));
        plan
    }

    pub(crate) fn build(plan: &BuildPlan, decompiled: &Cell<usize>) -> BuildSummary {
        let counting = |chm: &Path, cache: &Path| {
            if se_index::sdk::cached_decompile(chm, cache).is_none() {
                decompiled.set(decompiled.get().saturating_add(1));
            }
            se_index::sdk::decompile_help(chm, cache)
        };
        index_build::build_with(plan, &mut |_| {}, &counting).unwrap()
    }

    pub(crate) fn print_summary(summary: &BuildSummary) {
        let help = summary.help.as_ref().unwrap();
        println!(
            "  libraries {}, help pages read {} (skipped {}), contents entries {:?}",
            summary.libraries.len(),
            help.pages,
            help.pages_skipped.len(),
            help.toc_entries
        );
        println!(
            "  samples {} (left out {}), sample programs {} {:?} (left out {})",
            help.samples,
            help.samples_skipped,
            help.program_files(),
            help.programs,
            help.programs_skipped
        );
        println!(
            "  SDK parts used {:?}, found but unused {:?}, missing {:?}, help source {:?}, \
             failure {}",
            summary.sdk.used,
            summary.sdk.unused,
            summary.sdk.missing,
            summary.sdk.help_source,
            summary.sdk.help_failure.is_some()
        );
        println!("  help pages matched / unmatched by kind:");
        for (kind, m) in &summary.report.pages {
            let all = m.matched.saturating_add(m.unmatched);
            let share = if all == 0 { 0.0 } else { m.matched as f64 * 100.0 / all as f64 };
            println!("    {kind:?}: {} / {} ({share:.1}% matched)", m.matched, m.unmatched);
        }
        println!("  rows:");
        for (table, n) in &summary.report.rows {
            println!("    {table:<20} {n}");
        }
        println!(
            "  index size: {} ({} bytes), builder {:.2?}, whole build {:.2?}",
            human_size(summary.index_bytes),
            summary.index_bytes,
            summary.report.duration,
            summary.elapsed
        );
    }
}

use support::*;

#[tokio::test]
#[ignore = "needs Solid Edge with its SDK in <install root>\\SDK (SE_MCP_INSTALL) and the two \
            downloads (SE_MCP_SDK_ARCHIVES)"]
async fn real_build_with_the_sdk_then_every_tool() {
    let root = env_dir("SE_MCP_INSTALL");
    let dir = common::scratch("sdk-real-build");

    let plan = plan(&root, &dir);
    let decompiled = Cell::new(0usize);
    let started = Instant::now();
    let first = build(&plan, &decompiled);
    println!("first build (cold help cache): {:.2?}", started.elapsed());
    print_summary(&first);
    let cold_runs = decompiled.get();
    let started = Instant::now();
    let second = build(&plan, &decompiled);
    println!("second build (warm help cache): {:.2?}", started.elapsed());
    print_summary(&second);
    assert!(first.sdk.help_failure.is_none(), "{:?}", first.sdk.help_failure);
    let listed = se_index::sdk::listed_pages(&root.join("SDK").join("sesdk.chm")).unwrap().len();
    println!("pages the help file lists: {listed}");
    assert_eq!(first.help.as_ref().unwrap().pages, listed);
    assert_eq!(second.help.as_ref().unwrap().pages, listed);
    assert!(first.help.as_ref().unwrap().program_files() > 0);
    // The second build reused the cache: no decompile ran, and help was still indexed.
    assert_eq!(cold_runs, 1);
    assert_eq!(decompiled.get(), 1);
    assert_eq!(second.sdk.help_source, first.sdk.help_source);

    let index_path = dir.join("index.db");
    let index = Index::open(&index_path).unwrap();
    let mut by_language: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for s in index.list_samples(None).unwrap() {
        let entry = by_language.entry(s.language.label().to_owned()).or_default();
        if s.id.starts_with(se_index::db::SAMPLE_PROGRAMS_PREFIX) {
            entry.1 += 1;
        } else {
            entry.0 += 1;
        }
    }
    println!("samples by language (API samples, sample programs): {by_language:?}");

    // A member that has a help page with remarks or examples, picked at run time.
    let members = index
        .search("Add", &SearchFilters { library: None, kinds: vec![HitKind::Member] }, 50, 0)
        .unwrap();
    let mut documented = None;
    for hit in &members.hits {
        let Some((type_name, member)) = hit.qualified_name.split_once('.') else { continue };
        let found = index.member(type_name, member, hit.library.as_deref()).unwrap();
        if found.first().is_some_and(|m| m.remarks.is_some() || !m.examples.is_empty()) {
            documented = Some((type_name.to_owned(), member.to_owned(), hit.library.clone()));
            break;
        }
    }
    let (type_name, member, library) = documented.expect("no documented member among the hits");
    drop(index);

    let home = dir.join("installed").join("SDK");
    let (client_io, server_io) = tokio::io::duplex(1 << 22);
    let server = SolidEdgeServer::with_options(ServerOptions {
        index: index_path,
        build_command: "solidedge-mcp index build".to_owned(),
        mode: Mode::Engineer,
        sdk: SdkSettings {
            explicit: None,
            install_root: None,
            install_from_env: false,
            user_home: Some(home.clone()),
        },
        audit: solidedge_mcp::audit::AuditSetting::Off,
    });
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    let client = ().serve(client_io).await.unwrap();
    println!("tools listed: {}", client.list_all_tools().await.unwrap().len());
    let sources: Vec<String> = archives().iter().map(|p| p.display().to_string()).collect();
    let calls: Vec<(&str, Value)> = vec![
        ("se_api_search", json!({"query": member})),
        ("se_api_type", json!({"name": type_name, "library": library})),
        ("se_api_member", json!({"type": type_name, "member": member, "library": library})),
        ("se_api_enum", json!({"value": "1", "limit": 20})),
        ("se_api_guide", json!({})),
        ("se_api_search", json!({"query": "sample", "kinds": ["sample"]})),
        ("se_sdk_status", json!({})),
        ("se_sdk_install", json!({"sources": sources})),
        ("se_sdk_status", json!({})),
    ];
    for (tool, args) in calls {
        let Value::Object(map) = args else { panic!("arguments must be an object") };
        let started = Instant::now();
        let result =
            client.call_tool(CallToolRequestParams::new(tool).with_arguments(map)).await.unwrap();
        let elapsed = started.elapsed();
        let text: String =
            result.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
        println!(
            "  {tool}: {elapsed:.2?}, {} chars, {} lines, error {:?}, has remarks {}, has \
             examples {}",
            text.chars().count(),
            text.lines().count(),
            result.is_error,
            text.contains("Remarks:"),
            text.contains("```")
        );
        assert_ne!(result.is_error, Some(true), "{tool}");
        if tool == "se_api_member" {
            assert!(text.contains("Remarks:") || text.contains("```"), "no help in the member");
        }
    }
    client.cancel().await.unwrap();
    let status = SdkHome::inspect(&home);
    assert!(status.missing().is_empty(), "{:?}", status.missing());
}

#[test]
#[ignore = "needs the two SDK downloads in a folder (SE_MCP_SDK_ARCHIVES)"]
fn real_sdk_install_into_a_scratch_home() {
    let dir = common::scratch("sdk-real-install");
    let home = dir.join("SDK");
    let mut args: Vec<OsString> = vec!["sdk".into(), "install".into()];
    args.extend(archives().into_iter().map(OsString::from));
    args.push("--sdk".into());
    args.push(home.clone().into());
    let data = dir.display().to_string();
    let vars = [("LOCALAPPDATA", data.as_str())];
    let env = FixedEnv(&vars);
    let mut console = Console::new(Vec::new(), Vec::new());
    let started = Instant::now();
    let code = run_with(args, &env, &mut console, Hooks::real());
    let elapsed = started.elapsed();
    let (out, _) = console.into_parts();
    let out = String::from_utf8(out).unwrap();
    let placed = out.lines().filter(|l| l.starts_with("  placed ")).count();
    println!("sdk install: exit {code}, {placed} parts placed, {elapsed:.2?}");
    for line in out.lines().filter(|l| l.starts_with("  Left out ")) {
        println!("sdk install:{line}");
    }
    assert_eq!(code, 0);
    let status = SdkHome::inspect(&home);
    assert!(status.missing().is_empty(), "{:?}", status.missing());
    fs::remove_dir_all(&dir).unwrap();
}
