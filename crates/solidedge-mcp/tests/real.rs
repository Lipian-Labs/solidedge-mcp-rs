// SPDX-License-Identifier: MIT OR Apache-2.0
//! Builds an index from the real Solid Edge installation on this machine (and, in the second
//! test, an extracted SDK help folder) and runs every tool once through the server. Ignored by
//! default: Solid Edge and its SDK are Siemens-owned and never part of the repository.
//!
//! ```powershell
//! cargo test --release -p solidedge-mcp --test real -- --ignored --nocapture
//! $env:SE_MCP_SDK = "<sdk folder>"
//! cargo test --release -p solidedge-mcp --test real -- --ignored --nocapture
//! ```
//!
//! `SE_MCP_INSTALL` picks an installation, otherwise the registry is asked. The index goes to a
//! scratch folder under the target directory, never into the installation. Every name used in a
//! query is picked from the data at run time; counts, names and timings are printed only.
#![cfg(windows)]

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use se_index::db::{Index, UnmatchReason};
use se_index::help::PageKind;
use se_index::idl::{Library, TypeDef};
use serde_json::{Value, json};
use solidedge_mcp::index_build::{
    self, BuildPlan, BuildSummary, SdkPlan, SignatureSource, human_size,
};
use solidedge_mcp::paths::{self, ProcessEnv};
use solidedge_mcp::server::SolidEdgeServer;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    pub(crate) fn profile() -> &'static str {
        if cfg!(debug_assertions) { "debug" } else { "release" }
    }

    pub(crate) fn program() -> PathBuf {
        match paths::named_install(None, &ProcessEnv) {
            Some((path, _)) => paths::program_dir(&path).unwrap(),
            None => se_com::typelib::find_install_dir().expect("no Solid Edge installation found"),
        }
    }

    pub(crate) fn build(name: &str, with_help: bool) -> BuildSummary {
        let dir = common::scratch(&format!("real-{name}-{}", profile()));
        let sdk = if with_help {
            let (sdk, _) = paths::named_sdk(None, &ProcessEnv).expect("set SE_MCP_SDK");
            SdkPlan::at(&sdk, Some(dir.join("help cache")))
        } else {
            SdkPlan::none()
        };
        let plan = BuildPlan {
            index: dir.join("index.db"),
            signatures: SignatureSource::TypeLibraries { program: program() },
            sdk,
        };
        let started = Instant::now();
        let summary = index_build::build(&plan, &mut |_| {}).unwrap();
        println!(
            "profile {}: build {:.2?} (builder alone {:.2?})",
            profile(),
            started.elapsed(),
            summary.report.duration
        );
        println!("libraries read: {}", summary.libraries.len());
        for lib in &summary.libraries {
            println!("  {} ({}): {} types", lib.name, lib.file, lib.types);
        }
        println!("skipped: {}", summary.skipped.len());
        for s in &summary.skipped {
            println!("  {}: {}", s.file, s.reason);
        }
        println!("rows:");
        for (table, n) in &summary.report.rows {
            println!("  {table:<20} {n}");
        }
        println!("index size: {} ({} bytes)", human_size(summary.index_bytes), summary.index_bytes);
        summary
    }

    /// Names to query, picked from the libraries: the interface with the most members, its
    /// member with the most parameters, an enumeration with more than three values, one of its
    /// values, and a word from a member name.
    pub(crate) struct Picks {
        pub(crate) type_name: String,
        pub(crate) member: String,
        pub(crate) an_enum: String,
        pub(crate) value: String,
        pub(crate) word: String,
    }

    pub(crate) fn picks() -> Picks {
        let files = se_com::typelib::discover_type_libraries(&program(), &[]).unwrap();
        let libraries: Vec<Library> =
            files.iter().filter_map(|f| se_com::typelib::read_type_library(f).ok()).collect();
        let biggest = libraries
            .iter()
            .flat_map(|l| l.types.iter())
            .filter_map(|t| match t {
                TypeDef::Interface(i) if !i.members.is_empty() => Some(i),
                _ => None,
            })
            .max_by_key(|i| i.members.len())
            .unwrap();
        let member = biggest.members.iter().max_by_key(|m| m.params.len()).unwrap().name.clone();
        let an_enum = libraries
            .iter()
            .flat_map(|l| l.types.iter())
            .filter_map(|t| match t {
                TypeDef::Enum(e) if e.values.len() > 3 => Some(e),
                _ => None,
            })
            .nth(5)
            .unwrap();
        let word = member
            .char_indices()
            .skip(1)
            .find(|(_, c)| c.is_uppercase())
            .map_or_else(|| member.clone(), |(at, _)| member[..at].to_owned());
        Picks {
            type_name: biggest.name.clone(),
            member,
            an_enum: an_enum.name.clone(),
            value: an_enum.values[1].name.clone(),
            word,
        }
    }

    /// Run every tool once through an in-process server; print sizes and timings.
    pub(crate) async fn run_tools(index: PathBuf, with_help: bool) {
        let p = picks();
        println!(
            "queries: type {}, member {}, enum {}, value {}, word {}",
            p.type_name, p.member, p.an_enum, p.value, p.word
        );
        let started = Instant::now();
        drop(Index::open(&index).unwrap());
        println!("  Index::open: {:.2?}", started.elapsed());
        let (client_io, server_io) = tokio::io::duplex(1 << 22);
        let server = SolidEdgeServer::new(index, "solidedge-mcp index build".to_owned());
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        let client = ().serve(client_io).await.unwrap();
        let mut calls: Vec<(&str, Value)> = vec![
            ("se_api_search", json!({"query": p.word})),
            ("se_api_search", json!({"query": p.type_name})),
            ("se_api_type", json!({"name": p.type_name})),
            ("se_api_type", json!({"name": p.type_name, "members": ["methods"], "limit": 20})),
            ("se_api_member", json!({"type": p.type_name, "member": p.member})),
            ("se_api_enum", json!({"name": p.an_enum})),
            ("se_api_enum", json!({"value": p.value})),
            ("se_api_enum", json!({"value": "1", "limit": 50})),
            ("se_api_guide", json!({})),
        ];
        if with_help {
            calls.push(("se_api_search", json!({"query": "create new", "kinds": ["topic"]})));
        }
        for (tool, args) in calls {
            let Value::Object(map) = args.clone() else { panic!("arguments must be an object") };
            let started = Instant::now();
            let result = client
                .call_tool(CallToolRequestParams::new(tool).with_arguments(map))
                .await
                .unwrap();
            let elapsed = started.elapsed();
            let text: String =
                result.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
            let first = text.lines().next().unwrap_or("");
            println!(
                "  {tool} {args}: {elapsed:.2?}, {} chars, {} lines, error {:?}; first line: {first}",
                text.chars().count(),
                text.lines().count(),
                result.is_error
            );
            assert_ne!(result.is_error, Some(true), "{tool}: {text}");
        }
        client.cancel().await.unwrap();
    }
}

use support::*;

#[tokio::test]
#[ignore = "needs Solid Edge installed"]
async fn real_install_signatures_only() {
    let summary = build("signatures", false);
    assert!(!summary.libraries.is_empty());
    assert!(summary.help.is_none());
    run_tools(summary.index.clone(), false).await;
}

#[tokio::test]
#[ignore = "needs Solid Edge and an extracted SDK help folder"]
async fn real_install_with_sdk_help() {
    let summary = build("help", true);
    let help = summary.help.as_ref().unwrap();
    println!(
        "help pages read {}, skipped {}, contents entries {:?}, samples {} (left out {})",
        help.pages,
        help.pages_skipped.len(),
        help.toc_entries,
        help.samples,
        help.samples_skipped
    );
    println!("help pages matched / unmatched by kind:");
    for (kind, m) in &summary.report.pages {
        let all = m.matched.saturating_add(m.unmatched);
        let share = if all == 0 { 0.0 } else { m.matched as f64 * 100.0 / all as f64 };
        println!("  {kind:?}: {} / {} ({share:.1}% matched)", m.matched, m.unmatched);
    }
    let mut by_reason: BTreeMap<(String, UnmatchReason, bool), Vec<&str>> = BTreeMap::new();
    for u in &summary.report.unmatched {
        let event = u.file_name.to_ascii_lowercase().ends_with("_ev.html");
        by_reason.entry((format!("{:?}", u.kind), u.reason, event)).or_default().push(&u.file_name);
    }
    println!("unmatched by (kind, reason, event page):");
    for ((kind, reason, event), names) in &by_reason {
        println!("  {kind} {reason:?} event={event}: {}", names.len());
        for name in names.iter().take(10) {
            println!("      {name}");
        }
    }
    println!("help labels:");
    for l in &summary.report.labels {
        println!("  {} -> {:?} ({:?})", l.label, l.library, l.rule);
    }
    let absent: std::collections::BTreeSet<String> = summary
        .report
        .unmatched
        .iter()
        .filter(|u| u.kind == PageKind::Member && u.reason == UnmatchReason::NoType)
        .filter_map(|u| u.file_name.split('~').nth(1).map(str::to_lowercase))
        .collect();
    println!("distinct type names of member pages with no such type: {}", absent.len());
    assert!(summary.report.pages_of(PageKind::Member).matched > 0);
    run_tools(summary.index.clone(), true).await;
}
