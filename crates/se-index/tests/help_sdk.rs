// SPDX-License-Identifier: MIT OR Apache-2.0
//! Runs the help extractor over a real Solid Edge SDK copy on this machine and reports what it
//! found. Ignored by default: the SDK is Siemens-owned and never part of the repository.
//!
//! ```sh
//! SE_MCP_SDK=/path/to/sdk cargo test -p se-index --test help_sdk -- --ignored --nocapture
//! ```
//!
//! Without `SE_MCP_SDK` it looks for `sdk/` at the workspace root. Counts are printed only.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use se_index::help::{
    ApiDoc, HelpPage, PageKind, PageOutcome, SampleLanguage, list_pages, read_page, read_samples,
    read_toc,
};

fn sdk_root() -> PathBuf {
    let path = std::env::var_os("SE_MCP_SDK").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("sdk")
    });
    assert!(
        path.join("chm_extract").is_dir(),
        "no Solid Edge SDK copy at {}: set SE_MCP_SDK to the SDK folder (the one holding \
         chm_extract/ and API_Samples/) or put a junction at <workspace>/sdk",
        path.display()
    );
    path
}

/// Every text field of a page, for the directive-residue check.
fn texts(page: &HelpPage) -> Vec<&str> {
    let mut out = vec![page.title.as_str()];
    out.extend(page.see_also.iter().map(|l| l.text.as_str()));
    if let Some(topic) = page.topic() {
        out.push(&topic.text);
    }
    if let Some(api) = page.api() {
        let ApiDoc {
            kind_line,
            description,
            syntax,
            parameters,
            returns,
            remarks,
            examples,
            example_text,
            entries,
            constants,
            fields,
            ..
        } = api;
        out.extend(kind_line.as_deref());
        out.push(description);
        out.extend(returns.as_deref());
        out.extend(remarks.as_deref());
        out.extend(example_text.as_deref());
        out.extend(syntax.iter().chain(examples).map(|c| c.code.as_str()));
        for p in parameters {
            out.extend([p.name.as_str(), p.description.as_str()]);
        }
        for e in entries {
            out.extend([e.group.as_str(), e.name.as_str(), e.description.as_str()]);
        }
        for c in constants {
            out.extend([c.name.as_str(), c.value.as_str(), c.description.as_str()]);
        }
        for f in fields {
            out.extend([f.name.as_str(), f.type_text.as_str(), f.description.as_str()]);
        }
    }
    out
}

#[test]
#[ignore = "needs a real Solid Edge SDK copy"]
fn extracts_the_whole_sdk() {
    let sdk = sdk_root();
    let help = sdk.join("chm_extract");

    let started = Instant::now();
    let pages = list_pages(&help).expect("list help pages");
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut empty_description: BTreeMap<String, usize> = BTreeMap::new();
    let mut api_kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let mut diagnostics: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors = Vec::new();
    let (mut with_examples, mut with_parameters, mut with_syntax, mut with_remarks) = (0, 0, 0, 0);
    let (mut with_entries, mut with_constants, mut topics_with_code) = (0, 0, 0);
    let mut residue = Vec::new();
    let mut parsed: Vec<HelpPage> = Vec::with_capacity(pages.len());
    for path in &pages {
        match read_page(path) {
            Ok(PageOutcome::Parsed(page)) => parsed.push(*page),
            Ok(PageOutcome::Skipped { reason, .. }) => {
                *skipped.entry(format!("{reason:?}")).or_default() += 1;
            }
            Err(err) => errors.push(err.to_string()),
        }
    }
    let parse_time = started.elapsed();

    for page in &parsed {
        let kind = format!("{:?}", page.name.kind());
        *by_kind.entry(kind.clone()).or_default() += 1;
        for d in &page.diagnostics {
            let key = format!("{d:?}");
            let key = key.split('(').next().unwrap_or("").to_owned();
            *diagnostics.entry(key).or_default() += 1;
        }
        if texts(page).iter().any(|t| t.contains("%%") || t.contains("$$")) {
            residue.push(page.file_name.clone());
        }
        if let Some(api) = page.api() {
            *api_kinds.entry(format!("{:?}", api.kind)).or_default() += 1;
            if api.description.is_empty() {
                *empty_description.entry(kind).or_default() += 1;
            }
            with_examples += usize::from(!api.examples.is_empty());
            with_parameters += usize::from(!api.parameters.is_empty());
            with_syntax += usize::from(!api.syntax.is_empty());
            with_remarks += usize::from(api.remarks.is_some());
            with_entries += usize::from(!api.entries.is_empty());
            with_constants += usize::from(!api.constants.is_empty());
        }
        if page.topic().is_some_and(|t| !t.code.is_empty()) {
            topics_with_code += 1;
        }
    }

    println!("help pages listed: {}", pages.len());
    println!("parsed: {}, skipped: {skipped:?}, errors: {}", parsed.len(), errors.len());
    println!("pages by kind: {by_kind:?}");
    println!("API pages by documented kind: {api_kinds:?}");
    println!("API pages with an empty description, by kind: {empty_description:?}");
    println!(
        "API pages with syntax {with_syntax}, parameters {with_parameters}, examples \
         {with_examples}, remarks {with_remarks}, listings {with_entries}, enum constants \
         {with_constants}; topic pages with code {topics_with_code}"
    );
    println!("diagnostics: {diagnostics:?}");
    println!("pages with %%/$$ directive residue: {}", residue.len());
    for name in residue.iter().take(10) {
        println!("  residue in {name}");
    }
    println!("wall time reading and parsing all pages: {parse_time:.2?}");

    let started = Instant::now();
    let toc = read_toc(&help.join("sesdk.hhc")).expect("read the table of contents");
    let toc_time = started.elapsed();
    let files: HashSet<String> = pages
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let index = toc.index_by_local();
    let max_depth = toc.entries.iter().map(|e| e.depth).max().unwrap_or(0);
    let missing = toc
        .entries
        .iter()
        .filter_map(|e| e.local.as_deref())
        .filter(|l| !files.contains(*l))
        .count();
    let topics = parsed.iter().filter(|p| p.name.kind() == PageKind::Topic).count();
    let topics_in_toc = parsed
        .iter()
        .filter(|p| p.name.kind() == PageKind::Topic && index.contains_key(p.file_name.as_str()))
        .count();
    println!(
        "table of contents: {} entries, max depth {max_depth}, {missing} pointing at no file, \
         {topics_in_toc}/{topics} topic pages listed, parsed in {toc_time:.2?}",
        toc.entries.len()
    );

    let started = Instant::now();
    let samples = read_samples(&sdk.join("API_Samples").join("Samples")).expect("read samples");
    let samples_time = started.elapsed();
    let mut by_language: BTreeMap<String, usize> = BTreeMap::new();
    let mut projects: BTreeMap<String, HashSet<&str>> = BTreeMap::new();
    for f in &samples.files {
        let language = match f.language {
            SampleLanguage::CSharp => "C#",
            SampleLanguage::VisualBasic => "Visual Basic",
        };
        *by_language.entry(language.to_owned()).or_default() += 1;
        projects.entry(language.to_owned()).or_default().insert(&f.project);
    }
    let mut sample_skips: BTreeMap<String, usize> = BTreeMap::new();
    for s in &samples.skipped {
        *sample_skips.entry(format!("{:?}", s.reason)).or_default() += 1;
    }
    let project_counts: BTreeMap<&String, usize> =
        projects.iter().map(|(k, v)| (k, v.len())).collect();
    println!(
        "samples: files by language {by_language:?}, projects {project_counts:?}, skipped \
         {sample_skips:?}, read in {samples_time:.2?}"
    );

    assert!(errors.is_empty(), "hard errors: {errors:?}");
    assert!(residue.is_empty(), "directive residue in {} pages", residue.len());
    assert!(!toc.entries.is_empty(), "empty table of contents");
    assert!(!samples.files.is_empty(), "no sample files");
}
