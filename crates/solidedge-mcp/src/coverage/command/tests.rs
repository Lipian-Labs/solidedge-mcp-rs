// SPDX-License-Identifier: MIT OR Apache-2.0
//! `coverage` through the command-line parser, and run on a small index of invented IDL.

use std::ffi::OsString;
use std::io;
use std::path::Path;

use se_index::db::IndexBuilder;
use se_index::idl::{ParseOptions, parse_idl};

use super::*;
use crate::cli::{Command, EXIT_USAGE, USAGE, parse, run as run_cli};
use crate::scratch::Scratch;

/// One dispinterface whose members get five verdicts, and a plain interface not counted.
const IDL: &str = r#"
    [uuid(7A6B5C4D-0000-4000-8000-00000000D001)]
    library DemoLib {
        [uuid(7A6B5C4D-0000-4000-8000-00000000D002)]
        dispinterface Widget {
            properties:
            methods:
                [id(1), propget] long Size();
                [id(2)] void Spin([in] double Turns);
                [id(3)] void SaveAll();
                [id(0)] IDispatch* Item([in] VARIANT Index);
                [id(4)] void Stamp([in] DATE When);
        };
        [odl, uuid(7A6B5C4D-0000-4000-8000-00000000D003)]
        interface IPlainSocket : IUnknown {
            HRESULT _stdcall Plug();
            HRESULT _stdcall Unplug();
        };
    };
"#;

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

/// Runs a command line; the exit code, stdout and stderr.
fn run_line(list: &[&str]) -> (u8, String, String) {
    let mut console = Console::new(Vec::new(), Vec::new());
    let code = run_cli(args(list), &paths::FixedEnv(&[]), &mut console);
    let (out, err) = console.into_parts();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    (code, text(out), text(err))
}

#[test]
fn the_parser_reads_coverage_and_its_options() {
    let some = |p: &str| Some(PathBuf::from(p));
    assert_eq!(parse(args(&["coverage"])), Ok(Command::Coverage(CoverageArgs::default())));
    assert_eq!(
        parse(args(&["coverage", "--index", "a.db", "--out=r.md"])),
        Ok(Command::Coverage(CoverageArgs { index: some("a.db"), out: some("r.md") }))
    );
    assert_eq!(
        parse(args(&["coverage", "--out", "r.md"])),
        Ok(Command::Coverage(CoverageArgs { index: None, out: some("r.md") }))
    );
    assert_eq!(parse(args(&["coverage", "--help"])), Ok(Command::Help));
    assert!(USAGE.contains("solidedge-mcp coverage [--index <file>] [--out <file>]"));
}

#[test]
fn the_parser_refuses_wrong_coverage_options() {
    assert_eq!(err(&["coverage", "--out"]), "--out needs a value");
    assert_eq!(err(&["coverage", "--out="]), "--out needs a value");
    assert_eq!(err(&["coverage", "--out", "a", "--out", "b"]), "--out given twice");
    assert_eq!(err(&["coverage", "--sdk", "x"]), "unknown option '--sdk' for coverage");
    assert_eq!(err(&["coverage", "-q"]), "unknown option '-q' for coverage");
    assert_eq!(err(&["index", "stats", "--out", "x"]), "unknown option '--out' for stats");
    assert_eq!(err(&["coverage", "extra"]), "unexpected argument 'extra'");
    let (code, _, _) = run_line(&["coverage", "--out"]);
    assert_eq!(code, EXIT_USAGE);
}

#[test]
fn a_missing_index_says_how_to_build_it() {
    let scratch = Scratch::new("coverage-missing");
    let path = scratch.path().join("none.db");
    let shown = path.display().to_string();
    let (code, out, err) = run_line(&["coverage", "--index", &shown]);
    assert_eq!(code, EXIT_FAILURE);
    assert!(out.is_empty());
    assert_eq!(
        err,
        format!(
            "solidedge-mcp: no index at {shown}. Build it first: solidedge-mcp index build \
             --index \"{shown}\"\n"
        )
    );
}

/// The lines of the report on [`IDL`] that carry its counts.
const EXPECTED_LINES: [&str; 6] = [
    "| Reachable by `se_get` | 1 | 20.0% |",
    "| Reachable by `se_call` (full mode) | 2 | 40.0% |",
    "| Refused: a parameter type that cannot be passed | 1 | 20.0% |",
    "| Refused: denied by name in every mode | 1 | 20.0% |",
    "| readonly | 1 | 50.0% |",
    "| DemoLib | 5 | 1 | 2 | 2 |",
];

#[test]
fn the_report_goes_to_stdout_or_to_the_out_file() {
    let scratch = Scratch::new("coverage-run");
    let index = scratch.path().join("index.db");
    build_index(&index);
    let index = index.display().to_string();

    let (code, out, err) = run_line(&["coverage", "--index", &index]);
    assert_eq!((code, err.as_str()), (EXIT_OK, ""));
    for line in EXPECTED_LINES {
        assert!(out.lines().any(|l| l == line), "{line}\n{out}");
    }
    assert!(out.contains("Not counted: 2 members of 1 interfaces that are not dispatchable"));

    let file = scratch.path().join("coverage.md");
    let shown = file.display().to_string();
    let (code, written, err) = run_line(&["coverage", "--index", &index, "--out", &shown]);
    assert_eq!(code, EXIT_OK);
    assert!(written.is_empty());
    assert_eq!(err, format!("wrote the coverage report to {shown}\n"));
    let saved = std::fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
    assert_eq!(saved, out);
}

/// A writer that fails on writing, or only on flushing.
struct Broken {
    fail_writes: bool,
}

impl io::Write for Broken {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.fail_writes { Err(io::Error::other("disk full")) } else { Ok(buf.len()) }
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("disk full"))
    }
}

#[test]
fn a_report_that_cannot_reach_stdout_fails_the_command() {
    let scratch = Scratch::new("coverage-broken");
    let index = scratch.path().join("index.db");
    build_index(&index);
    let args = CoverageArgs { index: Some(index), out: None };
    for fail_writes in [true, false] {
        let mut console = Console::new(Broken { fail_writes }, Vec::new());
        assert_eq!(run(&args, &paths::FixedEnv(&[]), &mut console), EXIT_FAILURE, "{fail_writes}");
        let (_, err) = console.into_parts();
        let err = String::from_utf8(err).unwrap().replace("\r\n", "\n");
        assert_eq!(err, "solidedge-mcp: cannot write the report to stdout: disk full\n");
    }
}
