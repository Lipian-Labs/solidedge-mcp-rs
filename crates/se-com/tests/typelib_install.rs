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
    MAX_INTERFACES_PER_COCLASS, MAX_LIBRARY_STRING_BYTES, MAX_MEMBERS_PER_TYPE,
    MAX_PARAMS_PER_MEMBER, MAX_STRING_UNITS, MAX_TYPES_PER_LIBRARY, discover_type_libraries,
    find_install_dir, find_install_root, find_registered_type_libraries, find_type_libraries,
    read_type_library,
};
use se_index::idl::{InterfaceKind, Library, TypeDef, TypeRef};

/// The largest values found in the libraries read, to compare with the reader's caps. Measured on
/// the converted model, so plumbing members dropped by the reader are not counted, and the string
/// total counts each kept string once (the reader also counts the referenced-type names it copies
/// while resolving types, which are kept as type names).
#[derive(Default, Debug)]
struct Maxima {
    types: usize,
    members: usize,
    params: usize,
    interfaces: usize,
    string_units: usize,
    library_string_bytes: usize,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn measure(library: &Library, maxima: &mut Maxima) {
    let mut total = 0usize;
    let mut note = |text: &str, maxima: &mut Maxima| {
        let n = units(text);
        maxima.string_units = maxima.string_units.max(n);
        total = total.saturating_add(n.saturating_mul(2));
    };
    let type_name = |ty: &TypeRef| ty.to_string();
    note(&library.name, maxima);
    note(library.help_string.as_deref().unwrap_or(""), maxima);
    maxima.types = maxima.types.max(library.types.len());
    for ty in &library.types {
        note(ty.name(), maxima);
        match ty {
            TypeDef::Interface(i) => {
                note(i.help_string.as_deref().unwrap_or(""), maxima);
                maxima.members = maxima.members.max(i.members.len());
                for m in &i.members {
                    note(&m.name, maxima);
                    note(m.help_string.as_deref().unwrap_or(""), maxima);
                    note(&type_name(&m.return_type), maxima);
                    maxima.params = maxima.params.max(m.params.len());
                    for p in &m.params {
                        note(&p.name, maxima);
                        note(&type_name(&p.ty), maxima);
                        note(p.default_value.as_deref().unwrap_or(""), maxima);
                    }
                }
            }
            TypeDef::Enum(e) => {
                note(e.help_string.as_deref().unwrap_or(""), maxima);
                maxima.members = maxima.members.max(e.values.len());
                for v in &e.values {
                    note(&v.name, maxima);
                    note(v.help_string.as_deref().unwrap_or(""), maxima);
                }
            }
            TypeDef::Coclass(c) => {
                note(c.help_string.as_deref().unwrap_or(""), maxima);
                maxima.interfaces = maxima.interfaces.max(c.interfaces.len());
                for i in &c.interfaces {
                    note(&i.name, maxima);
                }
            }
            TypeDef::Module(m) => {
                maxima.members = maxima.members.max(m.constants.len());
                for c in &m.constants {
                    note(&c.name, maxima);
                    note(&c.value, maxima);
                }
            }
            TypeDef::Alias(a) => note(&type_name(&a.target), maxima),
            TypeDef::Record(_) => {}
        }
    }
    maxima.library_string_bytes = maxima.library_string_bytes.max(total);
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
    let mut maxima = Maxima::default();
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
        measure(&library, &mut maxima);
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
    println!("largest values found / reader caps:");
    let rows = [
        ("types in a library", maxima.types, MAX_TYPES_PER_LIBRARY),
        ("members in a type", maxima.members, MAX_MEMBERS_PER_TYPE),
        ("parameters of a member", maxima.params, MAX_PARAMS_PER_MEMBER),
        ("interfaces of a coclass", maxima.interfaces, MAX_INTERFACES_PER_COCLASS),
        ("string length (UTF-16 units)", maxima.string_units, MAX_STRING_UNITS),
        ("string data in a library (bytes)", maxima.library_string_bytes, MAX_LIBRARY_STRING_BYTES),
    ];
    for (what, found, cap) in rows {
        println!("  {what}: {found} / {cap}");
    }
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
