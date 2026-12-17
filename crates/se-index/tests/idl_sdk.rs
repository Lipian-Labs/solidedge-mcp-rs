// SPDX-License-Identifier: MIT OR Apache-2.0
//! Parses every IDL file of a real Solid Edge SDK copy and reports what it found.
//!
//! Ignored by default: it needs the SDK, which never enters the repository. Run it with
//! `$env:SE_MCP_SDK = "<sdk folder>"; cargo test -p se-index --test idl_sdk -- --ignored --nocapture`
//! (PowerShell); without
//! `SE_MCP_SDK` it looks for `sdk/` at the workspace root. The numbers it prints are for the
//! person running it and are not recorded anywhere.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use se_index::idl::{InterfaceKind, ParseOptions, TypeDef, parse_idl_file};

fn sdk_root() -> Option<PathBuf> {
    let root = match std::env::var_os("SE_MCP_SDK") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("sdk"),
    };
    root.is_dir().then_some(root)
}

fn kind_name(ty: &TypeDef) -> &'static str {
    match ty {
        TypeDef::Interface(i) if i.kind == InterfaceKind::Dispinterface => "dispinterface",
        TypeDef::Interface(_) => "interface",
        TypeDef::Coclass(_) => "coclass",
        TypeDef::Enum(_) => "enum",
        TypeDef::Alias(_) => "alias",
        TypeDef::Record(_) => "record",
        TypeDef::Module(_) => "module",
    }
}

#[test]
#[ignore = "needs a real Solid Edge SDK copy"]
fn parses_every_sdk_idl_file() {
    let Some(root) = sdk_root() else {
        panic!("no SDK found: set SE_MCP_SDK to the SDK folder or put a copy at <workspace>/sdk");
    };
    let idl_dir = root.join("chm_extract").join("idl");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&idl_dir)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", idl_dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("idl")))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .idl files under {}", idl_dir.display());

    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let total = Instant::now();
    for path in &files {
        let started = Instant::now();
        let parsed = parse_idl_file(path, &ParseOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let elapsed = started.elapsed();
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        let mut members = 0usize;
        let mut enum_values = 0usize;
        for library in &parsed.libraries {
            for ty in &library.types {
                *kinds.entry(kind_name(ty)).or_default() += 1;
                match ty {
                    TypeDef::Interface(i) => members += i.members.len(),
                    TypeDef::Enum(e) => enum_values += e.values.len(),
                    _ => {}
                }
            }
        }
        let name = path.file_name().unwrap().to_string_lossy();
        println!(
            "{name}: {} libraries, {kinds:?}, {members} members, {enum_values} enum values, \
             {} diagnostics, {elapsed:.2?}",
            parsed.libraries.len(),
            parsed.diagnostics.len(),
        );
        for diagnostic in &parsed.diagnostics {
            println!("  line {}: {}", diagnostic.line, diagnostic.message);
            // Group by the reason with quoted names removed.
            let reason: String = diagnostic
                .message
                .split('\'')
                .enumerate()
                .map(|(i, part)| if i % 2 == 1 { "_" } else { part })
                .collect();
            *reasons.entry(reason).or_default() += 1;
        }
    }
    println!("{} files in {:.2?}", files.len(), total.elapsed());
    for (reason, count) in &reasons {
        println!("{count:>6} x {reason}");
    }
}
