// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Markdown of a small hand-made tally, and the number formats.

use se_index::db::WalkSkipped;

use super::*;
use crate::coverage::set::{SetReason, SetVerdict};
use crate::coverage::tally::{ModeCounts, Provenance};

/// Counts `verdict` `times` times for `library`.
fn add(tally: &mut Tally, library: &str, (verdict, times): (Verdict, u32)) {
    for _ in 0..times {
        tally.totals.add(verdict);
        tally.libraries.entry(library.to_owned()).or_default().add(verdict);
    }
}

fn small_tally() -> Tally {
    let provenance = Provenance {
        solid_edge_version: Some("2030".to_owned()),
        built_on: Some("2030-01-02".to_owned()),
    };
    let mut tally = Tally::new(provenance);
    let parameter = |reason| Verdict::Refused(Refusal::Parameter(reason));
    for counted in [
        (Verdict::Get, 1200),
        (Verdict::Call, 300),
        (Verdict::Refused(Refusal::HelpOnly), 50),
        (parameter(ParamReason::ArrayOfObjects), 25),
        (Verdict::Refused(Refusal::Denied), 5),
    ] {
        add(&mut tally, "AlphaLib", counted);
    }
    for counted in [
        (Verdict::Get, 10),
        (Verdict::Refused(Refusal::Event), 20),
        (parameter(ParamReason::DateLike), 5),
        (Verdict::Refused(Refusal::ByReference), 15),
    ] {
        add(&mut tally, "BetaLib", counted);
    }
    tally.writable_properties = 7;
    let refused = SetVerdict::Refused;
    for (verdict, times) in [
        (SetVerdict::Writes, 3),
        (refused(SetReason::Parameters), 1),
        (refused(SetReason::Type), 1),
        (refused(SetReason::Application), 1),
        (refused(SetReason::DeniedName), 1),
    ] {
        (0..times).for_each(|_| tally.add_set(verdict));
    }
    tally.call_modes = ModeCounts { readonly: 2, engineer: 2, full: 300 };
    tally.skipped =
        WalkSkipped { plain_interfaces: 3, plain_members: 1234, help_only_elsewhere: 2 };
    tally
}

const GOLDEN: &str = r#"# Coverage of the generic tools

Index: Solid Edge 2030, built 2030-01-02.

Each member of a dispatchable type in the API index, and what `se_get` and `se_call` do with it. Made by `solidedge-mcp coverage`; counts only.

## Totals

| Verdict | Members | Share |
| --- | ---: | ---: |
| Reachable by `se_get` | 1,210 | 74.2% |
| Reachable by `se_call` (full mode) | 300 | 18.4% |
| Refused: only in the help, no signature | 50 | 3.1% |
| Refused: restricted | 0 | 0.0% |
| Refused: event | 20 | 1.2% |
| Refused: write-only property | 0 | 0.0% |
| Refused: variable arguments | 0 | 0.0% |
| Refused: by-reference output parameter | 15 | 0.9% |
| Refused: a parameter type that cannot be passed | 30 | 1.8% |
| Refused: denied by name in every mode | 5 | 0.3% |
| All members | 1,630 | 100.0% |

Properties that can be written: 7. `se_set` (full mode) writes 3; it refuses 1 that take parameters, 1 of a type it cannot pass, 1 on the application object and 1 by name in every mode. The readable ones count as reachable by `se_get` above.

## Methods `se_call` runs, by mode

| Mode | Methods | Share of reachable methods |
| --- | ---: | ---: |
| readonly | 2 | 0.7% |
| engineer | 2 | 0.7% |
| full | 300 | 100.0% |

## Parameter types that cannot be passed

| Reason | Members | Share of all members |
| --- | ---: | ---: |
| Array of objects | 25 | 1.5% |
| Record or unknown named type | 0 | 0.0% |
| Date, currency or decimal | 5 | 0.3% |
| Other | 0 | 0.0% |
| All parameter refusals | 30 | 1.8% |

## By library

| Library | Members | `se_get` | `se_call` | Refused |
| --- | ---: | ---: | ---: | ---: |
| AlphaLib | 1,580 | 1,200 | 300 | 80 |
| BetaLib | 50 | 10 | 0 | 40 |

Not counted: 1,234 members of 3 interfaces that are not dispatchable (no dispinterface and not dual), and 2 help pages of members of types the signatures do not have.
"#;

#[test]
fn a_small_tally_renders_as_the_golden_text() {
    assert_eq!(render(&small_tally()), GOLDEN);
}

#[test]
fn other_refusals_get_a_row_only_when_there_are_some() {
    let mut tally = small_tally();
    assert!(!render(&tally).contains(OTHER_ROW));
    add(&mut tally, "BetaLib", (Verdict::Refused(Refusal::Other), 1));
    assert!(render(&tally).contains("| Refused: other (none expected) | 1 | 0.1% |"));
}

#[test]
fn members_needing_too_many_arguments_get_a_row_only_when_there_are_some() {
    let mut tally = small_tally();
    assert!(!render(&tally).contains(TOO_MANY_ROW));
    add(&mut tally, "BetaLib", (Verdict::Refused(Refusal::TooManyArguments), 1));
    let text = render(&tally);
    let row = "| Refused: more arguments than the tools pass | 1 | 0.1% |";
    let denied = "| Refused: denied by name in every mode |";
    // In the order the check looks: after the parameter types, before the deny rule.
    assert!(text.find(row) < text.find(denied) && text.contains(row), "{text}");
}

#[test]
fn other_set_refusals_are_named_only_when_there_are_some() {
    let mut tally = small_tally();
    assert!(!render(&tally).contains(SET_OTHER));
    tally.add_set(SetVerdict::Refused(SetReason::Other));
    let text = render(&tally);
    let tail = "1 on the application object, 1 by name in every mode and 1 for other reasons. The";
    assert!(text.contains(tail), "{text}");
}

#[test]
fn lists_join_with_commas_and_a_last_and() {
    let parts = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    assert_eq!(listed(&parts(&[])), "");
    assert_eq!(listed(&parts(&["one"])), "one");
    assert_eq!(listed(&parts(&["one", "two"])), "one and two");
    assert_eq!(listed(&parts(&["one", "two", "three"])), "one, two and three");
}

#[test]
fn an_index_without_provenance_says_so() {
    let text = render(&Tally::default());
    assert!(text.contains("\nThe index records no version or build date.\n"));
    assert!(text.contains("| All members | 0 | 0.0% |"));
}

#[test]
fn numbers_have_thousands_separators() {
    let cases = [
        (0, "0"),
        (999, "999"),
        (1000, "1,000"),
        (123_456, "123,456"),
        (1_234_567, "1,234,567"),
        (u64::MAX, "18,446,744,073,709,551,615"),
    ];
    for (n, expected) in cases {
        assert_eq!(thousands(n), expected);
    }
}

#[test]
fn shares_have_one_decimal_rounded_to_the_nearest() {
    let cases = [
        ((0, 0), "0.0%"),
        ((5, 0), "0.0%"),
        ((1, 3), "33.3%"),
        ((2, 3), "66.7%"),
        ((1, 2000), "0.1%"),
        ((1, 2001), "0.0%"),
        ((7, 7), "100.0%"),
    ];
    for ((part, whole), expected) in cases {
        assert_eq!(percent(part, whole), expected, "{part} of {whole}");
    }
}
