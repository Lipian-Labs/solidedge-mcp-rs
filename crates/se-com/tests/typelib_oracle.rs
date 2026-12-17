// SPDX-License-Identifier: MIT OR Apache-2.0
//! Compares the type-library reader with the IDL parser on the same libraries.
//!
//! The SDK's IDL files are OLE/COM Object Viewer dumps of the type libraries Solid Edge installs,
//! so reading a library from the installation must give the same model as parsing its IDL dump.
//! For every IDL file under `<SDK>/chm_extract/idl` this test finds the installed library with the
//! same name (and uuid), compares the two structurally and reports every difference by category,
//! with a count and up to five examples each (`SE_MCP_ORACLE_EXAMPLES` raises the cap). The
//! examples go to the test output only.
//!
//! One thing the dump is known to lose is normalised, narrowly: the Object Viewer writes no
//! `helpstring` on enum constants, so a constant's help text is compared only when the dump has one.
//!
//! The SDK and the installation can come from different builds even when the library uuid and
//! version agree. Each side records the MIDL run that built it (`Created by MIDL version ... at
//! ...`, a custom attribute in the dump and a string in the library file). When both stamps are
//! found and equal, any difference fails the test. When they differ, the differences are API changes
//! between the two builds: they are reported, and the test fails only when a library cannot be read
//! or has no counterpart.
//!
//! Ignored by default: it needs Solid Edge installed and an SDK copy, neither of which is in the
//! repository. Run it with
//! `$env:SE_MCP_SDK = "<sdk folder>"; cargo test -p se-com --test typelib_oracle -- --ignored
//! --nocapture` (PowerShell);
//! without `SE_MCP_SDK` it looks for `sdk/` at the workspace root.
#![cfg(windows)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use se_com::typelib::{discover_type_libraries, find_install_dir, read_type_library};
use se_index::idl::{
    Coclass, Enum, Interface, InterfaceKind, Library, Member, MemberKind, ParseOptions, TypeDef,
    decode_idl_bytes, parse_idl_file,
};

const MIDL_STAMP: &str = "Created by MIDL version ";

fn sdk_root() -> Option<PathBuf> {
    let root = match std::env::var_os("SE_MCP_SDK") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("sdk"),
    };
    root.is_dir().then_some(root)
}

/// The MIDL stamp in the decoded text of an IDL dump: the text from [`MIDL_STAMP`] to the first
/// quote, line break or control character. Working on decoded text means a dump saved as UTF-16
/// (or with a byte-order mark) yields the same stamp as an ASCII one.
fn idl_midl_stamp(text: &str) -> Option<String> {
    let start = text.find(MIDL_STAMP)?;
    let stamp: String =
        text.get(start..)?.chars().take_while(|&c| !c.is_control() && c != '"').collect();
    Some(stamp.trim().to_owned())
}

/// The MIDL stamp in the bytes of a binary type library (a `.tlb` file or a module embedding one),
/// where the custom attribute is stored as single-byte text: the printable ASCII run from
/// [`MIDL_STAMP`] to the first quote, line break or control byte.
fn binary_midl_stamp(bytes: &[u8]) -> Option<String> {
    let needle = MIDL_STAMP.as_bytes();
    let start = bytes.windows(needle.len()).position(|w| w == needle)?;
    let text: Vec<u8> = bytes
        .get(start..)?
        .iter()
        .take_while(|&&b| (0x20..0x7f).contains(&b) && b != b'"')
        .copied()
        .collect();
    Some(String::from_utf8_lossy(&text).trim().to_owned())
}

/// The library file a discovered path names (a `file\N` resource index stripped).
fn library_file(path: &Path) -> PathBuf {
    if !path.is_file()
        && let Some(parent) = path.parent()
        && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.parse::<u32>().is_ok())
    {
        return parent.to_path_buf();
    }
    path.to_path_buf()
}

/// How many examples to keep per category: 5, or `SE_MCP_ORACLE_EXAMPLES` when set.
fn example_cap() -> usize {
    std::env::var("SE_MCP_ORACLE_EXAMPLES").ok().and_then(|v| v.parse().ok()).unwrap_or(5)
}

/// Differences grouped by category.
#[derive(Default)]
struct Diffs {
    by_category: BTreeMap<String, (usize, Vec<String>)>,
    /// Differences normalised away because the IDL dump is the lossy side.
    normalised: BTreeMap<String, usize>,
}

impl Diffs {
    fn add(&mut self, category: &str, example: String) {
        let cap = example_cap();
        let entry = self.by_category.entry(category.to_owned()).or_default();
        entry.0 = entry.0.saturating_add(1);
        if entry.1.len() < cap {
            entry.1.push(example);
        }
    }

    fn check<T: PartialEq + std::fmt::Debug>(
        &mut self,
        category: &str,
        place: &str,
        idl: &T,
        tlb: &T,
    ) {
        if idl != tlb {
            self.add(category, format!("{place}: idl {idl:?} / tlb {tlb:?}"));
        }
    }

    /// Compares two names, reporting a difference in letter case under its own category.
    fn check_name(&mut self, category: &str, place: &str, idl: &str, tlb: &str) {
        if idl == tlb {
            return;
        }
        if idl.eq_ignore_ascii_case(tlb) {
            self.add(&format!("{category} (letter case only)"), format!("{place}: {idl} / {tlb}"));
        } else {
            self.add(category, format!("{place}: idl {idl:?} / tlb {tlb:?}"));
        }
    }

    fn normalise(&mut self, what: &str) {
        let count = self.normalised.entry(what.to_owned()).or_default();
        *count = count.saturating_add(1);
    }

    fn merge(&mut self, other: Diffs) {
        let cap = example_cap();
        for (category, (count, examples)) in other.by_category {
            let entry = self.by_category.entry(category).or_default();
            entry.0 = entry.0.saturating_add(count);
            let room = cap.saturating_sub(entry.1.len());
            entry.1.extend(examples.into_iter().take(room));
        }
        for (what, count) in other.normalised {
            let total = self.normalised.entry(what).or_default();
            *total = total.saturating_add(count);
        }
    }

    fn total(&self) -> usize {
        self.by_category.values().map(|(count, _)| count).sum()
    }

    /// The report: a title line, then each category with its count and examples.
    fn render(&self, title: &str) -> String {
        let mut out = format!("{title}: {} differences\n", self.total());
        for (category, (count, examples)) in &self.by_category {
            let _ = writeln!(out, "  {count:>6} x {category}");
            for example in examples {
                let _ = writeln!(out, "           {example}");
            }
        }
        for (what, count) in &self.normalised {
            let _ = writeln!(out, "  ({count} normalised: {what})");
        }
        out
    }
}

fn kind_key(ty: &TypeDef) -> &'static str {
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

/// Types keyed by kind and lower-cased name: a type library keeps one spelling per name.
fn types_by_key(library: &Library) -> BTreeMap<(&'static str, String), &TypeDef> {
    library.types.iter().map(|ty| ((kind_key(ty), ty.name().to_lowercase()), ty)).collect()
}

fn kind_text(kind: MemberKind) -> &'static str {
    match kind {
        MemberKind::Method => "method",
        MemberKind::PropGet => "propget",
        MemberKind::PropPut => "propput",
        MemberKind::PropPutRef => "propputref",
        MemberKind::Property => "property",
    }
}

fn member_key(member: &Member) -> String {
    format!("{} [{}]", member.name.to_lowercase(), kind_text(member.kind))
}

fn compare_members(diffs: &mut Diffs, place: &str, idl: &[Member], tlb: &[Member]) {
    let idl_keys: Vec<String> = idl.iter().map(member_key).collect();
    let tlb_keys: Vec<String> = tlb.iter().map(member_key).collect();
    let idl_set: BTreeSet<&String> = idl_keys.iter().collect();
    let tlb_set: BTreeSet<&String> = tlb_keys.iter().collect();
    for missing in idl_set.difference(&tlb_set) {
        diffs.add("member only in IDL", format!("{place}.{missing}"));
    }
    for extra in tlb_set.difference(&idl_set) {
        diffs.add("member only in type library", format!("{place}.{extra}"));
    }
    let common = |keys: &[String]| -> Vec<String> {
        keys.iter().filter(|k| idl_set.contains(k) && tlb_set.contains(k)).cloned().collect()
    };
    if common(&idl_keys) != common(&tlb_keys) {
        diffs.add("member order", place.to_owned());
    }
    let mut tlb_by_key: BTreeMap<&String, Vec<&Member>> = BTreeMap::new();
    for (key, member) in tlb_keys.iter().zip(tlb) {
        tlb_by_key.entry(key).or_default().push(member);
    }
    let mut seen: BTreeMap<&String, usize> = BTreeMap::new();
    for (key, a) in idl_keys.iter().zip(idl) {
        let nth = seen.entry(key).or_default();
        let Some(b) = tlb_by_key.get(key).and_then(|list| list.get(*nth)) else { continue };
        *nth = nth.saturating_add(1);
        let here = format!("{place}.{} [{}]", a.name, kind_text(a.kind));
        diffs.check_name("member name", &here, &a.name, &b.name);
        diffs.check("member dispid", &here, &a.dispid, &b.dispid);
        diffs.check(
            "member return type",
            &here,
            &a.return_type.to_string(),
            &b.return_type.to_string(),
        );
        diffs.check("member returns_hresult", &here, &a.returns_hresult, &b.returns_hresult);
        diffs.check("member help string", &here, &a.help_string, &b.help_string);
        diffs.check("member flags", &here, &a.flags, &b.flags);
        if a.params.len() != b.params.len() {
            diffs.add(
                "parameter count",
                format!("{here}: idl {} / tlb {}", a.params.len(), b.params.len()),
            );
            continue;
        }
        for (i, (p, q)) in a.params.iter().zip(&b.params).enumerate() {
            let at = format!("{here} param {i}");
            diffs.check_name("parameter name", &at, &p.name, &q.name);
            diffs.check("parameter type", &at, &p.ty.to_string(), &q.ty.to_string());
            diffs.check("parameter direction", &at, &p.direction, &q.direction);
            diffs.check("parameter optional", &at, &p.optional, &q.optional);
            diffs.check("parameter default", &at, &p.default_value, &q.default_value);
        }
    }
}

fn compare_interface(diffs: &mut Diffs, place: &str, a: &Interface, b: &Interface) {
    diffs.check("interface uuid", place, &a.uuid, &b.uuid);
    diffs.check("interface base", place, &a.base, &b.base);
    diffs.check("interface help string", place, &a.help_string, &b.help_string);
    diffs.check("interface flags", place, &a.flags, &b.flags);
    compare_members(diffs, place, &a.members, &b.members);
}

fn compare_enum(diffs: &mut Diffs, place: &str, a: &Enum, b: &Enum) {
    diffs.check("enum uuid", place, &a.uuid, &b.uuid);
    diffs.check("enum help string", place, &a.help_string, &b.help_string);
    let names = |e: &Enum| e.values.iter().map(|v| v.name.to_lowercase()).collect::<Vec<_>>();
    let (idl_names, tlb_names) = (names(a), names(b));
    let idl_set: BTreeSet<&String> = idl_names.iter().collect();
    let tlb_set: BTreeSet<&String> = tlb_names.iter().collect();
    for missing in idl_set.difference(&tlb_set) {
        diffs.add("enum value only in IDL", format!("{place}.{missing}"));
    }
    for extra in tlb_set.difference(&idl_set) {
        diffs.add("enum value only in type library", format!("{place}.{extra}"));
    }
    let common = |list: &[String]| -> Vec<String> {
        list.iter().filter(|n| idl_set.contains(n) && tlb_set.contains(n)).cloned().collect()
    };
    if common(&idl_names) != common(&tlb_names) {
        diffs.add("enum value order", place.to_owned());
    }
    for v in &a.values {
        let Some(w) = b.values.iter().find(|w| w.name.eq_ignore_ascii_case(&v.name)) else {
            continue;
        };
        let at = format!("{place}.{}", v.name);
        diffs.check_name("enum value name", &at, &v.name, &w.name);
        diffs.check("enum value", &at, &v.value, &w.value);
        if v.help_string.is_none() && w.help_string.is_some() {
            diffs.normalise("enum value help strings the IDL dump does not write");
        } else {
            diffs.check("enum value help string", &at, &v.help_string, &w.help_string);
        }
    }
}

fn compare_coclass(diffs: &mut Diffs, place: &str, a: &Coclass, b: &Coclass) {
    diffs.check("coclass uuid", place, &a.uuid, &b.uuid);
    diffs.check("coclass help string", place, &a.help_string, &b.help_string);
    diffs.check("coclass flags", place, &a.flags, &b.flags);
    diffs.check("coclass interfaces", place, &a.interfaces, &b.interfaces);
}

fn compare_libraries(diffs: &mut Diffs, idl: &Library, tlb: &Library) {
    let lib = &idl.name;
    diffs.check("library help string", lib, &idl.help_string, &tlb.help_string);
    let imports = |l: &Library| l.imports.iter().map(|i| i.to_lowercase()).collect::<BTreeSet<_>>();
    diffs.check("library imports", lib, &imports(idl), &imports(tlb));
    let a = types_by_key(idl);
    let b = types_by_key(tlb);
    for (key, ty) in a.iter().filter(|(k, _)| !b.contains_key(*k)) {
        diffs.add("type only in IDL", format!("{lib}: {} {}", key.0, ty.name()));
    }
    for (key, ty) in b.iter().filter(|(k, _)| !a.contains_key(*k)) {
        diffs.add("type only in type library", format!("{lib}: {} {}", key.0, ty.name()));
    }
    for (key, x) in &a {
        let Some(y) = b.get(key) else { continue };
        let place = format!("{lib}.{}", x.name());
        diffs.check_name("type name", &place, x.name(), y.name());
        match (x, y) {
            (TypeDef::Interface(p), TypeDef::Interface(q)) => {
                compare_interface(diffs, &place, p, q)
            }
            (TypeDef::Enum(p), TypeDef::Enum(q)) => compare_enum(diffs, &place, p, q),
            (TypeDef::Coclass(p), TypeDef::Coclass(q)) => compare_coclass(diffs, &place, p, q),
            (TypeDef::Alias(p), TypeDef::Alias(q)) => {
                diffs.check("alias target", &place, &p.target.to_string(), &q.target.to_string());
                diffs.check("alias help string", &place, &p.help_string, &q.help_string);
            }
            (TypeDef::Record(p), TypeDef::Record(q)) => {
                diffs.check("record kind", &place, &p.kind, &q.kind);
                diffs.check("record help string", &place, &p.help_string, &q.help_string);
            }
            (TypeDef::Module(p), TypeDef::Module(q)) => {
                diffs.check("module help string", &place, &p.help_string, &q.help_string);
                diffs.check("module constants", &place, &p.constants, &q.constants);
            }
            _ => diffs.add("type kind", place),
        }
    }
}

#[test]
#[ignore = "needs Solid Edge installed and an SDK copy"]
fn type_libraries_match_the_sdk_idl_dumps() {
    let Some(sdk) = sdk_root() else {
        panic!("no SDK found: set SE_MCP_SDK to the SDK folder or put a copy at <workspace>/sdk");
    };
    let Some(program) = find_install_dir() else {
        panic!("no Solid Edge installation found: set SE_MCP_INSTALL or install Solid Edge");
    };

    let started = Instant::now();
    let mut installed: Vec<(PathBuf, Library)> = Vec::new();
    for path in discover_type_libraries(&program, &[]).unwrap() {
        let library = read_type_library(&path).unwrap_or_else(|e| panic!("{e}"));
        installed.push((path, library));
    }
    println!("read {} installed libraries in {:.2?}", installed.len(), started.elapsed());

    let idl_dir = sdk.join("chm_extract").join("idl");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&idl_dir)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", idl_dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("idl")))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .idl files under {}", idl_dir.display());

    let mut same_build = Diffs::default();
    let mut other_build = Diffs::default();
    let mut unmatched = Vec::new();
    let mut builds = Vec::new();
    for file in &files {
        let parsed = parse_idl_file(file, &ParseOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let idl_stamp = idl_midl_stamp(&decode_idl_bytes(&std::fs::read(file).unwrap()));
        for idl in &parsed.libraries {
            let candidates: Vec<&(PathBuf, Library)> =
                installed.iter().filter(|(_, l)| l.name == idl.name).collect();
            let chosen = candidates
                .iter()
                .find(|(_, l)| l.uuid == idl.uuid)
                .or_else(|| candidates.first())
                .copied();
            let Some((path, tlb)) = chosen else {
                unmatched.push(format!("{}: library {}", file.display(), idl.name));
                continue;
            };
            if tlb.uuid != idl.uuid || tlb.version != idl.version {
                println!(
                    "note: {} identity differs: idl {:?} {:?} / tlb {:?} {:?}",
                    idl.name, idl.uuid, idl.version, tlb.uuid, tlb.version
                );
            }
            let tlb_stamp =
                std::fs::read(library_file(path)).ok().and_then(|b| binary_midl_stamp(&b));
            let same = idl_stamp.is_some() && idl_stamp == tlb_stamp;
            builds.push(format!(
                "{}: {} (idl {:?} / installed {:?})",
                idl.name,
                if same { "same build" } else { "different builds" },
                idl_stamp,
                tlb_stamp
            ));
            let mut diffs = Diffs::default();
            compare_libraries(&mut diffs, idl, tlb);
            print!(
                "{}",
                diffs.render(&format!(
                    "{} vs {} ({} types / {} types, {})",
                    file.file_name().unwrap().to_string_lossy(),
                    path.file_name().unwrap().to_string_lossy(),
                    idl.types.len(),
                    tlb.types.len(),
                    if same { "same build" } else { "different builds" },
                ))
            );
            if same { same_build.merge(diffs) } else { other_build.merge(diffs) }
        }
    }
    println!();
    for line in &builds {
        println!("{line}");
    }
    println!();
    print!("{}", same_build.render("libraries from the same build (must not differ)"));
    print!(
        "{}",
        other_build.render("libraries from different builds (API changes, reported only)")
    );
    for missing in &unmatched {
        println!("no installed library for {missing}");
    }
    assert!(unmatched.is_empty(), "{} IDL libraries have no installed library", unmatched.len());
    assert_eq!(same_build.total(), 0, "a library from the same build differs from its IDL dump");
}

/// Synthetic stamp text; runs everywhere on Windows, needs no Siemens files.
#[test]
fn midl_stamp_is_found_in_decoded_utf16_and_in_binary_bytes() {
    let ascii = "custom(0, \"Created by MIDL version 1.2.3 at Thu Jan 01 00:00:00 1970\r\n\")";
    let expected = Some("Created by MIDL version 1.2.3 at Thu Jan 01 00:00:00 1970".to_owned());

    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(ascii.encode_utf16().flat_map(u16::to_le_bytes));
    // Raw UTF-16 bytes hide the stamp from a byte search; the decoded text does not.
    assert_eq!(binary_midl_stamp(&utf16), None);
    assert_eq!(idl_midl_stamp(&decode_idl_bytes(&utf16)), expected);
    assert_eq!(idl_midl_stamp(&decode_idl_bytes(ascii.as_bytes())), expected);

    let mut binary = b"MSFT\x02\x00\x01\x00\x00\x07".to_vec();
    binary.extend_from_slice(&ascii.as_bytes()[ascii.find("Created").unwrap()..]);
    binary.extend_from_slice(b"\x00\x00");
    assert_eq!(binary_midl_stamp(&binary), expected);
    assert_eq!(idl_midl_stamp("no stamp here"), None);
}
