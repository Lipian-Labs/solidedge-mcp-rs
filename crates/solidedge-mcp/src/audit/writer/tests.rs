// SPDX-License-Identifier: MIT OR Apache-2.0
//! The log files, each test in a scratch folder of its own.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::audit::record::Outcome;
use crate::scratch::Scratch;

const JANUARY: Month = Month { year: 2026, month: 1 };
const FEBRUARY: Month = Month { year: 2026, month: 2 };

fn folder(scratch: &Scratch, cap: u64) -> AuditFolder {
    AuditFolder { path: scratch.path().join("audit"), max_file_bytes: cap }
}

/// The names of the files in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

/// Every line of every file in `dir`, parsed.
fn parsed(dir: &Path) -> Vec<Value> {
    names(dir)
        .iter()
        .flat_map(|name| read(dir, name).lines().map(str::to_owned).collect::<Vec<_>>())
        .map(|line| serde_json::from_str(&line).unwrap())
        .collect()
}

#[test]
fn file_names_follow_the_month_and_part() {
    assert_eq!(file_name(JANUARY, 1), "audit-2026-01.jsonl");
    assert_eq!(file_name(JANUARY, 2), "audit-2026-01-2.jsonl");
    assert_eq!(file_name(Month { year: 2027, month: 12 }, 13), "audit-2027-12-13.jsonl");
}

#[test]
fn the_folder_is_created_and_lines_are_appended() {
    let scratch = Scratch::new("audit-append");
    let audit = folder(&scratch, MAX_FILE_BYTES_FOR_TESTS);
    let files = LogFiles::new(&AuditFolder { path: audit.path.join("deeper"), ..audit.clone() });
    files.append(b"{\"n\":1}\n", JANUARY).unwrap();
    files.append(b"{\"n\":2}\n", JANUARY).unwrap();
    let dir = audit.path.join("deeper");
    assert_eq!(names(&dir), ["audit-2026-01.jsonl"]);
    assert_eq!(read(&dir, "audit-2026-01.jsonl"), "{\"n\":1}\n{\"n\":2}\n");
}

#[test]
fn what_is_there_already_is_kept() {
    let scratch = Scratch::new("audit-keep");
    let audit = folder(&scratch, 1000);
    fs::create_dir_all(&audit.path).unwrap();
    fs::write(audit.path.join("audit-2026-01.jsonl"), "earlier\n").unwrap();
    LogFiles::new(&audit).append(b"later\n", JANUARY).unwrap();
    assert_eq!(read(&audit.path, "audit-2026-01.jsonl"), "earlier\nlater\n");
}

#[test]
fn a_full_file_rolls_over_to_the_next_part() {
    let scratch = Scratch::new("audit-roll");
    let audit = folder(&scratch, 1);
    let files = LogFiles::new(&audit);
    for line in ["a\n", "b\n", "c\n"] {
        files.append(line.as_bytes(), JANUARY).unwrap();
    }
    assert_eq!(
        names(&audit.path),
        ["audit-2026-01-2.jsonl", "audit-2026-01-3.jsonl", "audit-2026-01.jsonl"]
    );
    assert_eq!(read(&audit.path, "audit-2026-01.jsonl"), "a\n");
    assert_eq!(read(&audit.path, "audit-2026-01-2.jsonl"), "b\n");
    assert_eq!(read(&audit.path, "audit-2026-01-3.jsonl"), "c\n");
}

#[test]
fn a_file_goes_on_until_it_holds_the_cap() {
    let scratch = Scratch::new("audit-cap");
    let audit = folder(&scratch, 5);
    let files = LogFiles::new(&audit);
    // 4 bytes: under the cap, so the next line still goes there and passes it.
    files.append(b"abc\n", JANUARY).unwrap();
    files.append(b"def\n", JANUARY).unwrap();
    files.append(b"ghi\n", JANUARY).unwrap();
    assert_eq!(read(&audit.path, "audit-2026-01.jsonl"), "abc\ndef\n");
    assert_eq!(read(&audit.path, "audit-2026-01-2.jsonl"), "ghi\n");
}

#[test]
fn full_files_left_by_an_earlier_run_are_passed_over_and_kept() {
    let scratch = Scratch::new("audit-earlier");
    let audit = folder(&scratch, 4);
    fs::create_dir_all(&audit.path).unwrap();
    fs::write(audit.path.join("audit-2026-01.jsonl"), "full\n").unwrap();
    fs::write(audit.path.join("audit-2026-01-2.jsonl"), "full\n").unwrap();
    LogFiles::new(&audit).append(b"new\n", JANUARY).unwrap();
    assert_eq!(read(&audit.path, "audit-2026-01.jsonl"), "full\n");
    assert_eq!(read(&audit.path, "audit-2026-01-2.jsonl"), "full\n");
    assert_eq!(read(&audit.path, "audit-2026-01-3.jsonl"), "new\n");
}

/// Writes half of the bytes, then fails, as a full disk would.
fn half_then_fail(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    let half = bytes.get(..bytes.len().checked_div(2).unwrap()).unwrap();
    file.write_all(half)?;
    Err(io::Error::other("the disk is full"))
}

#[test]
fn a_line_broken_part_way_is_ended_before_the_next() {
    let scratch = Scratch::new("audit-broken");
    let audit = folder(&scratch, MAX_FILE_BYTES_FOR_TESTS);
    let mut files = LogFiles::new(&audit);
    files.write_bytes = half_then_fail;
    let err = files.append(b"{\"n\":1}\n", JANUARY).unwrap_err();
    assert_eq!(err.to_string(), "audit-2026-01.jsonl cannot be written: the disk is full");
    files.write_bytes = write_whole;
    files.append(b"{\"n\":2}\n", JANUARY).unwrap();
    files.append(b"{\"n\":3}\n", JANUARY).unwrap();
    assert_eq!(read(&audit.path, "audit-2026-01.jsonl"), "{\"n\"\n{\"n\":2}\n{\"n\":3}\n");
}

#[test]
fn a_file_that_cannot_be_opened_is_an_error() {
    let scratch = Scratch::new("audit-unopened");
    let audit = folder(&scratch, MAX_FILE_BYTES_FOR_TESTS);
    // A folder where the month's file should be: it cannot be opened to append.
    fs::create_dir_all(audit.path.join("audit-2026-01.jsonl")).unwrap();
    let files = LogFiles::new(&audit);
    assert!(files.append(b"a\n", JANUARY).is_err());
    files.append(b"b\n", FEBRUARY).unwrap();
    assert_eq!(read(&audit.path, "audit-2026-02.jsonl"), "b\n");
}

#[test]
fn a_new_month_starts_a_new_file() {
    let scratch = Scratch::new("audit-month");
    let audit = folder(&scratch, 1);
    let files = LogFiles::new(&audit);
    files.append(b"a\n", JANUARY).unwrap();
    files.append(b"b\n", JANUARY).unwrap();
    files.append(b"c\n", FEBRUARY).unwrap();
    assert_eq!(read(&audit.path, "audit-2026-02.jsonl"), "c\n");
}

#[test]
fn when_every_part_is_full_nothing_is_written() {
    let scratch = Scratch::new("audit-full");
    let audit = folder(&scratch, 1);
    fs::create_dir_all(&audit.path).unwrap();
    fs::write(audit.path.join(file_name(JANUARY, MAX_PARTS)), "x\n").unwrap();
    let err = LogFiles::new(&audit).free_file(JANUARY, MAX_PARTS).unwrap_err();
    assert_eq!(err.to_string(), "all 999 files of 2026-01 are full");
}

#[test]
fn a_folder_that_cannot_be_created_is_an_error() {
    let scratch = Scratch::new("audit-blocked");
    let blocker = scratch.path().join("a-file");
    fs::write(&blocker, "not a folder").unwrap();
    let audit = AuditFolder::new(blocker.join("audit"));
    let err = LogFiles::new(&audit).append(b"x\n", JANUARY).unwrap_err();
    assert!(matches!(err, AuditError::Folder(_)), "{err:?}");
    assert!(err.to_string().starts_with("the folder cannot be created: "), "{err}");
    let log = AuditLog::new(&audit, Mode::Full);
    assert!(log.start("se_part_new", &Map::new()).is_err());
    assert!(fs::metadata(&blocker).unwrap().is_file());
}

#[test]
fn a_call_writes_a_start_and_an_end_line_with_one_id() {
    let scratch = Scratch::new("audit-call");
    let audit = folder(&scratch, MAX_FILE_BYTES_FOR_TESTS);
    let log = AuditLog::new(&audit, Mode::Engineer);
    let args = json!({"sources": ["C:\\Downloads\\invented.zip"]});
    let first = log.start("se_sdk_install", args.as_object().unwrap()).unwrap();
    log.end(&first, &Ending::new(Outcome::Error, "Nothing placed.\nMore.")).unwrap();
    let second = log.start("se_part_new", &Map::new()).unwrap();
    log.end(&second, &Ending::new(Outcome::Done, "Created doc-1.")).unwrap();

    let lines = parsed(&audit.path);
    assert_eq!(lines.len(), 4);
    let pid = std::process::id();
    for (line, (id, phase, tool)) in lines.iter().zip([
        (1, "start", "se_sdk_install"),
        (1, "end", "se_sdk_install"),
        (2, "start", "se_part_new"),
        (2, "end", "se_part_new"),
    ]) {
        assert_eq!(line["id"], id, "{line}");
        assert_eq!(line["phase"], phase, "{line}");
        assert_eq!(line["tool"], tool, "{line}");
        assert_eq!(line["pid"], pid, "{line}");
        assert_eq!(line["mode"], "engineer", "{line}");
        let ts = line["ts"].as_str().unwrap();
        assert_eq!(ts.len(), "2026-01-15T09:30:00Z".len(), "{ts}");
        assert!(ts.ends_with('Z') && ts.as_bytes()[10] == b'T', "{ts}");
    }
    assert_eq!(lines[0]["args"], args);
    assert_eq!(lines[1]["args"], args);
    assert!(lines[0].get("outcome").is_none() && lines[0].get("ms").is_none());
    assert_eq!(lines[1]["outcome"], "error");
    assert_eq!(lines[1]["text"], "Nothing placed.");
    assert!(lines[1]["ms"].is_u64());
    assert_eq!(lines[3]["outcome"], "done");
    assert_eq!(lines[3]["args"], json!({}));
}

/// A cap no test reaches.
const MAX_FILE_BYTES_FOR_TESTS: u64 = 1_048_576;

#[test]
fn overlapping_calls_keep_every_line_whole() {
    const THREADS: usize = 8;
    const CALLS: usize = 25;
    let scratch = Scratch::new("audit-threads");
    let audit = folder(&scratch, MAX_FILE_BYTES_FOR_TESTS);
    let log = Arc::new(AuditLog::new(&audit, Mode::Full));
    let long = json!({"document": "z".repeat(150)});
    let workers: Vec<_> = (0..THREADS)
        .map(|_| {
            let log = Arc::clone(&log);
            let args = long.as_object().unwrap().clone();
            std::thread::spawn(move || {
                for _ in 0..CALLS {
                    let started = log.start("se_sketch", &args).unwrap();
                    log.end(&started, &Ending::new(Outcome::DryRun, "Dry run.")).unwrap();
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let lines = parsed(&audit.path);
    assert_eq!(lines.len(), 400, "two lines per call, every one whole");
    let mut ids: Vec<u64> = lines.iter().map(|l| l["id"].as_u64().unwrap()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids, (1..=200).collect::<Vec<u64>>());
}
