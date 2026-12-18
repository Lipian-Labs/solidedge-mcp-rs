// SPDX-License-Identifier: MIT OR Apache-2.0
//! Runs the coverage report on the real index of this machine (`SE_MCP_INDEX`, else the
//! per-user default) and checks that its totals add up (`se_set`'s verdicts on the writable
//! properties too) and that it holds counts only. Ignored
//! by default: the index is built from Siemens-owned type libraries and is never part of the
//! repository. Nothing of the report is printed.
//!
//! ```powershell
//! cargo test --release -p solidedge-mcp --test coverage_real -- --ignored --nocapture
//! ```

use std::collections::BTreeSet;

use se_index::db::Index;
use solidedge_mcp::coverage::{self, Counts, ParamReason, SetReason, SetVerdict, Verdict};
use solidedge_mcp::paths::{self, ProcessEnv};

/// Every word the report's own text uses: titles, column heads, row labels and sentences.
const REPORT_WORDS: &str = "
    a above All all and API are arguments Array as be build built By by call can cannot count
    counted counts Coverage coverage currency Date date decimal denied dispatchable
    dispinterface do dual Each Edge engineer event every expected full generic get have help in
    Index index interfaces it Library library Made mcp member Members members Methods methods
    Mode mode name named No no none Not not objects of ones only or Other other output pages
    Parameter parameter passed Properties properties property Reachable reachable readable
    readonly Reason Record records reference refusals Refused restricted runs se Share signature
    signatures Solid solidedge that The the tool tools Totals type types unknown variable
    Verdict version what with write writes written more than pass set refuses take parameters
    on application object for reasons
";

/// The runs of letters in `line`.
fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty())
}

/// Checks that the verdict rows of `counts` add up to its total.
fn assert_adds_up(counts: &Counts) {
    let verdicts = [Verdict::Get, Verdict::Call];
    let reached: u64 = verdicts.iter().map(|v| counts.get(*v)).sum();
    assert_eq!(reached.checked_add(counts.refused()), Some(counts.total()));
    let reasons = [
        ParamReason::ArrayOfObjects,
        ParamReason::NamedType,
        ParamReason::DateLike,
        ParamReason::Other,
    ];
    let by_reason: u64 = reasons.iter().map(|r| counts.parameter(*r)).sum();
    assert_eq!(by_reason, counts.parameters());
}

#[test]
#[ignore = "reads the real index of this machine"]
fn the_report_on_the_real_index_adds_up_and_holds_counts_only() {
    let (path, _) = paths::index_path(None, &ProcessEnv).unwrap();
    if !path.is_file() {
        println!("no index at the default path; nothing to check");
        return;
    }
    let tally = coverage::scan(&Index::open(&path).unwrap()).unwrap();
    assert!(tally.totals.total() > 0, "the index has no dispatchable members");
    assert_adds_up(&tally.totals);
    let per_library: u64 = tally.libraries.values().map(Counts::total).sum();
    assert_eq!(per_library, tally.totals.total());
    tally.libraries.values().for_each(assert_adds_up);
    assert!(tally.call_modes.full <= tally.totals.get(Verdict::Call));
    assert_eq!(tally.set.total(), tally.writable_properties, "every writable property is judged");
    let reasons = [
        SetReason::Parameters,
        SetReason::Type,
        SetReason::Application,
        SetReason::DeniedName,
        SetReason::Other,
    ];
    let refused: u64 = reasons.iter().map(|r| tally.set.get(SetVerdict::Refused(*r))).sum();
    assert_eq!(refused.checked_add(tally.set.get(SetVerdict::Writes)), Some(tally.set.total()));
    println!(
        "se_set writes {} of {} writable properties",
        tally.set.get(SetVerdict::Writes),
        tally.writable_properties
    );

    let mut allowed: BTreeSet<&str> = REPORT_WORDS.split_whitespace().collect();
    let p = &tally.provenance;
    let meta = [p.solid_edge_version.as_deref(), p.built_on.as_deref()];
    allowed.extend(meta.into_iter().flatten().flat_map(words));
    allowed.extend(tally.libraries.keys().flat_map(|name| words(name)));
    let report = coverage::render(&tally);
    for (number, line) in report.lines().enumerate() {
        // Only the line number is shown, so a failure prints no text of the index.
        let known = words(line).all(|w| allowed.contains(w));
        assert!(known, "line {number} has a word outside the allow-list");
    }
    let lines = report.lines().count();
    println!("checked {lines} report lines over {} libraries", tally.libraries.len());
}
