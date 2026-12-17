// SPDX-License-Identifier: MIT OR Apache-2.0
//! Builds the full index from a real Solid Edge SDK copy on this machine and reports what it
//! wrote. Ignored by default: the SDK is Siemens-owned and never part of the repository.
//!
//! ```powershell
//! $env:SE_MCP_SDK = "<sdk folder>"
//! cargo test --release -p se-index --test db_sdk -- --ignored --nocapture
//! ```
//!
//! Without `SE_MCP_SDK` it looks for `sdk/` at the workspace root. The database goes to a
//! scratch folder under the target directory; counts, names and timings are printed only. The
//! queries it times are picked from the parsed data at run time, so no API name is written here.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use se_index::db::{
    HitKind, Index, IndexBuilder, META_BUILT_AT, META_SOURCE_KIND, SearchFilters, UnmatchReason,
};
use se_index::help::{PageKind, PageOutcome, list_pages, read_page, read_samples, read_toc};
use se_index::idl::{ParseOptions, TypeDef, parse_idl_file};

fn sdk_root() -> PathBuf {
    let path = std::env::var_os("SE_MCP_SDK").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("sdk")
    });
    assert!(
        path.join("chm_extract").is_dir(),
        "no Solid Edge SDK copy at {}: set SE_MCP_SDK to the SDK folder",
        path.display()
    );
    path
}

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use std::time::Instant;

    /// Run `f`, print how long it took, return its result.
    pub(crate) fn time<T>(label: &str, f: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let out = f();
        println!("  {label}: {:.2?}", started.elapsed());
        out
    }
}

use support::time;

#[test]
#[ignore = "needs a real Solid Edge SDK copy"]
fn builds_the_whole_sdk() {
    let sdk = sdk_root();
    let help = sdk.join("chm_extract");
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    println!("profile: {profile}");

    // Parse everything first, so the build time below is the database's alone.
    let started = Instant::now();
    let mut idl_files: Vec<PathBuf> = std::fs::read_dir(help.join("idl"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("idl")))
        .collect();
    idl_files.sort();
    let mut libraries = Vec::new();
    for path in &idl_files {
        libraries.extend(parse_idl_file(path, &ParseOptions::default()).unwrap().libraries);
    }
    let pages: Vec<_> = list_pages(&help)
        .unwrap()
        .iter()
        .filter_map(|p| match read_page(p).unwrap() {
            PageOutcome::Parsed(page) => Some(page),
            PageOutcome::Skipped { .. } => None,
        })
        .collect();
    let toc = read_toc(&help.join("sesdk.hhc")).unwrap();
    let samples = read_samples(&sdk.join("API_Samples").join("Samples")).unwrap();
    println!(
        "parsed {} IDL files, {} help pages, {} contents entries, {} samples in {:.2?}",
        idl_files.len(),
        pages.len(),
        toc.entries.len(),
        samples.files.len(),
        started.elapsed()
    );

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("db-sdk-{profile}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("index.sqlite");

    let started = Instant::now();
    let mut builder = IndexBuilder::create(&path).unwrap();
    for library in &libraries {
        builder.add_library(library).unwrap();
    }
    let signatures = started.elapsed();
    for page in &pages {
        builder.add_help_page(page).unwrap();
    }
    builder.set_toc(&toc).unwrap();
    for sample in &samples.files {
        builder.add_sample(sample).unwrap();
    }
    builder.set_meta(META_SOURCE_KIND, "idl").unwrap();
    builder.set_meta(META_BUILT_AT, "test run").unwrap();
    let loaded = started.elapsed();
    let report = builder.finish().unwrap();
    let total = started.elapsed();
    println!(
        "build ({profile}): signatures {signatures:.2?}, all rows {loaded:.2?}, finished (link, \
         search index, commit) {total:.2?}; report duration {:.2?}",
        report.duration
    );
    println!("file size: {:.1} MiB", std::fs::metadata(&path).unwrap().len() as f64 / 1048576.0);
    println!("rows:");
    for (table, n) in &report.rows {
        println!("  {table:<20} {n}");
    }
    println!("twin interfaces merged into a dispinterface group: {}", report.twin_interfaces);
    println!("help labels:");
    for mapping in &report.labels {
        println!("  {} -> {:?} ({:?})", mapping.label, mapping.library, mapping.rule);
    }
    println!("help pages matched / unmatched:");
    for (kind, m) in &report.pages {
        let all = m.matched + m.unmatched;
        let share = if all == 0 { 0.0 } else { m.matched as f64 * 100.0 / all as f64 };
        println!("  {kind:?}: {} / {} ({share:.1}% matched)", m.matched, m.unmatched);
    }
    let mut by_reason: BTreeMap<(String, UnmatchReason, bool), Vec<&str>> = BTreeMap::new();
    for u in &report.unmatched {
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
    // Member pages whose type is absent: how many distinct types.
    let absent_types: std::collections::BTreeSet<String> = report
        .unmatched
        .iter()
        .filter(|u| u.kind == PageKind::Member && u.reason == UnmatchReason::NoType)
        .filter_map(|u| u.file_name.split('~').nth(1).map(str::to_lowercase))
        .collect();
    println!("distinct type names of member pages with no such type: {}", absent_types.len());

    // Representative queries, picked from the data.
    let biggest = libraries
        .iter()
        .flat_map(|l| l.types.iter())
        .filter_map(|t| match t {
            TypeDef::Interface(i) if !i.members.is_empty() => Some(i),
            _ => None,
        })
        .max_by_key(|i| i.members.len())
        .unwrap();
    let member = &biggest.members.iter().max_by_key(|m| m.params.len()).unwrap().name;
    let an_enum = libraries
        .iter()
        .flat_map(|l| l.types.iter())
        .filter_map(|t| match t {
            TypeDef::Enum(e) if e.values.len() > 3 => Some(e),
            _ => None,
        })
        .nth(5)
        .unwrap();
    let word = biggest
        .members
        .iter()
        .find_map(|m| {
            let mut words = m.name.chars().skip(1).collect::<String>();
            words.retain(char::is_alphanumeric);
            let split = m.name.char_indices().skip(1).find(|(_, c)| c.is_uppercase())?.0;
            let tail = &m.name[split..];
            (tail.len() > 4 && !words.is_empty()).then(|| tail.to_owned())
        })
        .unwrap_or_else(|| "data".to_owned());
    let prefix: String = biggest.name.chars().take(4).collect();
    println!(
        "queries (type {}, member {member}, enum {}, word {word}, prefix {prefix}):",
        biggest.name, an_enum.name
    );
    let index = time("open", || Index::open(&path).unwrap());
    let all = SearchFilters::default();
    let r = time("search exact type name", || index.search(&biggest.name, &all, 20, 0).unwrap());
    println!("    total {}, first {:?}", r.total, r.hits.first().map(|h| &h.qualified_name));
    let r = time("search prefix", || index.search(&prefix, &all, 20, 0).unwrap());
    println!("    total {}, first {:?}", r.total, r.hits.first().map(|h| &h.qualified_name));
    let r = time("search CamelCase word", || index.search(&word, &all, 20, 0).unwrap());
    println!("    total {}, first {:?}", r.total, r.hits.first().map(|h| &h.qualified_name));
    let r = time("search two prose words", || index.search("create new", &all, 20, 0).unwrap());
    println!("    total {}, all terms {}", r.total, r.all_terms);
    let members_only = SearchFilters { library: None, kinds: vec![HitKind::Member] };
    let r =
        time("search members only, page 3", || index.search("get", &members_only, 20, 40).unwrap());
    println!("    total {}, hits {}", r.total, r.hits.len());
    let r = time("search hostile", || index.search("\"*:-( NEAR OR", &all, 20, 0).unwrap());
    println!("    total {}", r.total);
    let t = time("type_by_name", || index.type_by_name(&biggest.name, None).unwrap());
    println!(
        "    candidates {}, properties {}, methods {}, events {}",
        t.len(),
        t.first().map_or(0, |t| t.properties.len()),
        t.first().map_or(0, |t| t.methods.len()),
        t.first().map_or(0, |t| t.events.len())
    );
    let m = time("member", || index.member(&biggest.name, member, None).unwrap());
    println!("    found {}, help {}", m.len(), m.first().is_some_and(|m| m.help_page.is_some()));
    let e = time("enum_by_name", || index.enum_by_name(&an_enum.name, None).unwrap());
    println!("    values {}", e.first().map_or(0, |e| e.values.len()));
    let v = time("enum_value_lookup by number", || index.enum_value_lookup("1", 50).unwrap());
    println!("    hits {}", v.len());
    let topics = time("list_topics", || index.list_topics(None).unwrap().unwrap());
    println!("    top-level entries {}", topics.len());
    let samples = time("list_samples", || index.list_samples(None).unwrap());
    println!("    samples {}", samples.len());
    let stats = time("stats", || index.stats().unwrap());
    println!("    has help {}, missing {:?}", stats.has_help, stats.missing);

    let member_pages = report.pages_of(PageKind::Member);
    assert!(member_pages.matched > 0);
}
