// SPDX-License-Identifier: MIT OR Apache-2.0
//! Adding members up, and the provenance read from the `meta` table.

use se_index::db::MemberKind;

use super::*;
use crate::coverage::set::SetReason;
use crate::coverage::testing::member;

#[test]
fn members_are_counted_per_verdict_library_and_mode() {
    let mut tally = Tally::default();
    let item = member("Item", MemberKind::Method, &["method"]);
    let spin = member("Spin", MemberKind::Method, &["method"]);
    let girth = member("Girth", MemberKind::Property, &["get", "put"]);
    let mut other = member("Spun", MemberKind::Event, &[]);
    other.library = "OtherLib".to_owned();
    tally.add(&item, Verdict::Call);
    tally.add(&spin, Verdict::Call);
    tally.add(&girth, Verdict::Get);
    tally.add(&other, Verdict::Refused(Refusal::Event));

    assert_eq!(tally.totals.total(), 4);
    assert_eq!(tally.totals.get(Verdict::Call), 2);
    assert_eq!(tally.totals.refused(), 1);
    assert_eq!(tally.libraries.len(), 2);
    assert_eq!(tally.libraries["DemoLib"].total(), 3);
    assert_eq!(tally.libraries["OtherLib"].refused(), 1);
    assert_eq!(tally.writable_properties, 1);
    assert_eq!(tally.call_modes, ModeCounts { readonly: 1, engineer: 1, full: 2 });
}

#[test]
fn se_set_verdicts_are_counted_apart_from_the_members() {
    let mut tally = Tally::default();
    let type_refused = SetVerdict::Refused(SetReason::Type);
    for verdict in [SetVerdict::Writes, type_refused, type_refused] {
        tally.add_set(verdict);
    }
    assert_eq!(tally.set.total(), 3);
    assert_eq!(tally.set.get(type_refused), 2);
    assert_eq!(tally.set.get(SetVerdict::Refused(SetReason::Application)), 0);
    assert_eq!(tally.totals.total(), 0);
}

#[test]
fn parameter_refusals_add_up_over_their_reasons() {
    let mut counts = Counts::default();
    for reason in [ParamReason::ArrayOfObjects, ParamReason::DateLike, ParamReason::DateLike] {
        counts.add(Verdict::Refused(Refusal::Parameter(reason)));
    }
    counts.add(Verdict::Refused(Refusal::Denied));
    assert_eq!(counts.parameters(), 3);
    assert_eq!(counts.parameter(ParamReason::DateLike), 2);
    assert_eq!(counts.parameter(ParamReason::NamedType), 0);
    assert_eq!(counts.refused(), 4);
}

#[test]
fn provenance_keeps_the_version_and_the_build_date() {
    let meta = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    };
    let full = meta(&[("built_at", "2030-01-02T03:04:05Z"), ("solid_edge_version", "2030")]);
    assert_eq!(
        Provenance::from_meta(&full),
        Provenance {
            solid_edge_version: Some("2030".to_owned()),
            built_on: Some("2030-01-02".to_owned())
        }
    );
    let blank = meta(&[("solid_edge_version", " "), ("source_kind", "idl")]);
    assert_eq!(Provenance::from_meta(&blank), Provenance::default());
}
