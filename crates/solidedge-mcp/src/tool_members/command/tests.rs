// SPDX-License-Identifier: MIT OR Apache-2.0
//! `tool-members` through the command-line parser, and run on a small index of invented IDL
//! with invented manifests.

use std::ffi::OsString;
use std::path::Path;

use se_index::db::IndexBuilder;
use se_index::idl::{ParseOptions, parse_idl};

use super::*;
use crate::cli::{Command, EXIT_USAGE, USAGE, parse, run as run_cli};
use crate::paths;
use crate::scratch::Scratch;
use crate::tool_members::manifest::{Mark, TypeManifest};

/// One dispinterface with four members.
const IDL: &str = r#"
    [uuid(7A6B5C4D-0000-4000-8000-00000000E001)]
    library DemoLib {
        [uuid(7A6B5C4D-0000-4000-8000-00000000E002)]
        dispinterface Widget {
            properties:
            methods:
                [id(1), propget] double Size();
                [id(2), propget] long Kind();
                [id(3)] void Spin([in] double Turns);
                [id(4)] void Delete();
        };
    };
"#;

/// A manifest that matches [`IDL`]: one member of each mark, `Kind` not listed.
static GOOD: ToolManifest = ToolManifest {
    tool: "se_widget",
    types: &[TypeManifest {
        library: "DemoLib",
        type_name: "Widget",
        members: &[
            ("size", Mark::Offered("size")),
            ("Spin", Mark::Used),
            ("Delete", Mark::NotApplicable("read by the generic tools")),
        ],
    }],
};

/// A manifest with a member and a type the index does not have, and a member listed twice.
static BAD: ToolManifest = ToolManifest {
    tool: "se_widget",
    types: &[
        TypeManifest {
            library: "DemoLib",
            type_name: "Widget",
            members: &[("Wobble", Mark::Used), ("Spin", Mark::Used), ("spin", Mark::Used)],
        },
        TypeManifest { library: "DemoLib", type_name: "Gadget", members: &[] },
    ],
};

/// The row of [`GOOD`]'s type in the report.
const GOOD_ROW: &str = "| `Widget` | 4 | 1 | 1 | 1 | 1 |";

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn err(list: &[&str]) -> String {
    parse(args(list)).unwrap_err().0
}

/// Builds the index of [`IDL`] at `path`.
fn build_index(path: &Path) {
    let mut builder = IndexBuilder::create(path).unwrap();
    for library in &parse_idl(IDL, &ParseOptions::default()).unwrap().libraries {
        builder.add_library(library).unwrap();
    }
    builder.finish().unwrap();
}

/// Turns the bytes written to stdout or stderr into text.
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap().replace("\r\n", "\n")
}

/// Runs `args` on `tools`; the exit code, stdout and stderr.
fn run_on(args: &ToolMembersArgs, tools: &[&ToolManifest]) -> (u8, String, String) {
    let mut console = Console::new(Vec::new(), Vec::new());
    let code = run_with(args, &mut console, (&paths::FixedEnv(&[]), tools));
    let (out, err) = console.into_parts();
    (code, text(out), text(err))
}

/// A scratch folder holding the index of [`IDL`], and the index's path.
fn demo_index(label: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(label);
    let index = scratch.path().join("index.db");
    build_index(&index);
    (scratch, index)
}

#[test]
fn the_parser_reads_tool_members_and_its_options() {
    let some = |p: &str| Some(PathBuf::from(p));
    assert_eq!(
        parse(args(&["tool-members"])),
        Ok(Command::ToolMembers(ToolMembersArgs::default()))
    );
    assert_eq!(
        parse(args(&["tool-members", "--index", "a.db", "--out=r.md", "--names"])),
        Ok(Command::ToolMembers(ToolMembersArgs {
            index: some("a.db"),
            out: some("r.md"),
            names: true
        }))
    );
    assert_eq!(parse(args(&["tool-members", "--help"])), Ok(Command::Help));
    assert!(USAGE.contains("solidedge-mcp tool-members [--index <file>] [--out <file>] [--names]"));
}

#[test]
fn the_parser_refuses_wrong_tool_members_options() {
    assert_eq!(err(&["tool-members", "--out"]), "--out needs a value");
    assert_eq!(err(&["tool-members", "--names", "--names"]), "--names given twice");
    assert_eq!(err(&["tool-members", "--names=yes"]), "--names takes no value");
    assert_eq!(err(&["tool-members", "--sdk", "x"]), "unknown option '--sdk' for tool-members");
    assert_eq!(err(&["coverage", "--names"]), "unknown option '--names' for coverage");
    assert_eq!(err(&["tool-members", "extra"]), "unexpected argument 'extra'");
    let mut console = Console::new(Vec::new(), Vec::new());
    let code = run_cli(args(&["tool-members", "--out"]), &paths::FixedEnv(&[]), &mut console);
    assert_eq!(code, EXIT_USAGE);
}

#[test]
fn a_missing_index_says_how_to_build_it() {
    let scratch = Scratch::new("tool-members-missing");
    let path = scratch.path().join("none.db");
    let (code, out, err) =
        run_on(&ToolMembersArgs { index: Some(path.clone()), ..ToolMembersArgs::default() }, &[]);
    assert_eq!(code, EXIT_FAILURE);
    assert!(out.is_empty());
    let shown = path.display();
    assert_eq!(
        err,
        format!(
            "solidedge-mcp: no index at {shown}. Build it first: solidedge-mcp index build \
             --index \"{shown}\"\n"
        )
    );
}

#[test]
fn the_report_counts_each_mark_and_goes_to_stdout_or_the_out_file() {
    let (scratch, index) = demo_index("tool-members-run");
    let args = ToolMembersArgs { index: Some(index.clone()), ..ToolMembersArgs::default() };
    let (code, out, err) = run_on(&args, &[&GOOD]);
    assert_eq!((code, err.as_str()), (EXIT_OK, ""));
    assert!(out.lines().any(|line| line == GOOD_ROW), "{out}");
    assert!(out.contains("## `se_widget`"), "{out}");
    assert!(!out.contains("`Kind`"), "names without --names: {out}");

    let file = scratch.path().join("tool-members.md");
    let args = ToolMembersArgs { out: Some(file.clone()), ..args };
    let (code, written, err) = run_on(&args, &[&GOOD]);
    assert_eq!(code, EXIT_OK);
    assert!(written.is_empty());
    assert_eq!(err, format!("wrote the tool members report to {}\n", file.display()));
    let saved = std::fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
    assert_eq!(saved, out);
}

#[test]
fn names_lists_the_members_the_manifest_leaves_out() {
    let (_scratch, index) = demo_index("tool-members-names");
    let args = ToolMembersArgs { index: Some(index), names: true, ..ToolMembersArgs::default() };
    let (code, out, _) = run_on(&args, &[&GOOD]);
    assert_eq!(code, EXIT_OK);
    assert!(out.contains("Missing members:\n\n- `Widget`: `Kind`"), "{out}");
}

#[test]
fn entries_the_index_does_not_have_fail_the_command_and_are_named() {
    let (_scratch, index) = demo_index("tool-members-bad");
    let args = ToolMembersArgs { index: Some(index), ..ToolMembersArgs::default() };
    let (code, out, err) = run_on(&args, &[&BAD]);
    assert_eq!(code, EXIT_FAILURE);
    assert!(out.contains("| `Gadget` (not in the index) | 0 | 0 | 0 | 0 | 0 |"), "{out}");
    assert!(out.contains("Not counted: 3 manifest entries"), "{out}");
    assert_eq!(
        err,
        "solidedge-mcp: se_widget lists Widget.Wobble, which the index does not have\n\
         solidedge-mcp: se_widget lists Widget.spin more than once\n\
         solidedge-mcp: se_widget drives the type DemoLib.Gadget, which the index does not have\n\
         solidedge-mcp: 3 manifest entries do not match the index; fix the manifests under \
         src/tool_members/manifest\n"
    );
}

#[test]
fn the_real_manifests_fail_on_an_index_without_their_types() {
    let (_scratch, index) = demo_index("tool-members-real-manifests");
    let shown = index.display().to_string();
    let mut console = Console::new(Vec::new(), Vec::new());
    let line = args(&["tool-members", "--index", &shown]);
    let code = run_cli(line, &paths::FixedEnv(&[]), &mut console);
    assert_eq!(code, EXIT_FAILURE);
    let (out, err) = console.into_parts();
    assert!(text(out).contains("## `se_hole`"));
    let err = text(err);
    let hole_data = "se_hole drives the type SolidEdgePart.HoleData, which the index does not have";
    assert!(err.contains(hole_data), "{err}");
}
