// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reads every type library of the local Solid Edge installation and reports what it found.
//!
//! Ignored by default: it needs Solid Edge installed, which CI does not have. Run it with
//! `cargo test -p se-com --test typelib_install -- --ignored --nocapture`; `SE_MCP_INSTALL` picks
//! an installation, otherwise the registry is asked. The numbers it prints are for the person
//! running it and are not recorded anywhere.
#![cfg(windows)]

use std::collections::BTreeMap;
use std::time::Instant;

use se_com::typelib::{
    discover_type_libraries, find_install_dir, find_install_root, find_registered_type_libraries,
    find_type_libraries, read_type_library,
};
use se_index::idl::{InterfaceKind, TypeDef};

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
#[ignore = "needs Solid Edge installed"]
fn reads_every_installed_type_library() {
    let Some(program) = find_install_dir() else {
        panic!("no Solid Edge installation found: set SE_MCP_INSTALL or install Solid Edge");
    };
    println!("install root: {:?}", find_install_root());
    println!("program folder: {}", program.display());

    let started = Instant::now();
    let tlb_files = find_type_libraries(&program).unwrap();
    let registered = find_registered_type_libraries(&program);
    let libraries = discover_type_libraries(&program, &[]).unwrap();
    println!(
        "discovery: {} *.tlb files, {} registered libraries under the folder, {} to read, {:.2?}",
        tlb_files.len(),
        registered.len(),
        libraries.len(),
        started.elapsed()
    );
    assert!(!libraries.is_empty(), "no type libraries under {}", program.display());

    let total = Instant::now();
    let mut failures = Vec::new();
    for path in &libraries {
        let started = Instant::now();
        let library = match read_type_library(path) {
            Ok(library) => library,
            Err(error) => {
                println!("{}: ERROR {error}", path.display());
                failures.push(format!("{}: {error}", path.display()));
                continue;
            }
        };
        let elapsed = started.elapsed();
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        let mut members = 0usize;
        let mut enum_values = 0usize;
        for ty in &library.types {
            *kinds.entry(kind_name(ty)).or_default() += 1;
            match ty {
                TypeDef::Interface(i) => members += i.members.len(),
                TypeDef::Enum(e) => enum_values += e.values.len(),
                _ => {}
            }
        }
        println!(
            "{} ({}): {kinds:?}, {members} members, {enum_values} enum values, {} imports, \
             {elapsed:.2?}",
            path.file_name().unwrap().to_string_lossy(),
            library.name,
            library.imports.len(),
        );
    }
    println!("{} libraries in {:.2?}", libraries.len(), total.elapsed());
    assert!(failures.is_empty(), "{} libraries failed:\n{}", failures.len(), failures.join("\n"));
}

#[test]
#[ignore = "needs Solid Edge installed"]
fn reads_from_another_thread_and_twice_on_one_thread() {
    let program = find_install_dir().expect("no Solid Edge installation found");
    let first = find_type_libraries(&program).unwrap().into_iter().next().expect("no *.tlb file");
    let here = read_type_library(&first).unwrap();
    let again = read_type_library(&first).unwrap();
    assert_eq!(here, again);
    let path = first.clone();
    let there = std::thread::spawn(move || read_type_library(&path).unwrap()).join().unwrap();
    assert_eq!(here, there);
}
