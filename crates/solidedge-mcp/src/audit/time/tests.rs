// SPDX-License-Identifier: MIT OR Apache-2.0
//! The civil-date arithmetic, against dates worked out by hand.

use std::time::Duration;

use super::*;

fn at(seconds: i64) -> String {
    UtcTime::from_unix_seconds(seconds).to_string()
}

#[test]
fn days_become_dates() {
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    assert_eq!(civil_from_days(31), (1970, 2, 1));
    // 2000 is a leap year (divisible by 400): 10957 days to its first day, 59 more to 29 February.
    assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    assert_eq!(civil_from_days(11_017), (2000, 3, 1));
    // 2100 is not (divisible by 100, not by 400).
    assert_eq!(civil_from_days(47_540), (2100, 2, 28));
    assert_eq!(civil_from_days(47_541), (2100, 3, 1));
    assert_eq!(civil_from_days(20_454), (2026, 1, 1));
    assert_eq!(civil_from_days(-719_528), (0, 1, 1));
    assert_eq!(civil_from_days(2_932_896), (9999, 12, 31));
}

#[test]
fn seconds_become_timestamps() {
    assert_eq!(at(0), "1970-01-01T00:00:00Z");
    assert_eq!(at(1_768_469_400), "2026-01-15T09:30:00Z");
    assert_eq!(at(951_825_600), "2000-02-29T12:00:00Z");
    assert_eq!(at(1_735_689_599), "2024-12-31T23:59:59Z");
    assert_eq!(at(1_735_689_600), "2025-01-01T00:00:00Z");
    assert_eq!(at(-1), "1969-12-31T23:59:59Z");
    assert_eq!(at(-86_400), "1969-12-31T00:00:00Z");
}

#[test]
fn times_out_of_range_are_clamped() {
    assert_eq!(at(i64::MAX), "9999-12-31T23:59:59Z");
    assert_eq!(at(i64::MIN), "0000-01-01T00:00:00Z");
    assert_eq!(at(MAX_SECS), "9999-12-31T23:59:59Z");
    assert_eq!(at(MIN_SECS), "0000-01-01T00:00:00Z");
}

#[test]
fn system_times_round_towards_the_past() {
    let show = |time: SystemTime| UtcTime::from_system(time).to_string();
    assert_eq!(show(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    let after = |d: Duration| UNIX_EPOCH.checked_add(d).unwrap();
    let before = |d: Duration| UNIX_EPOCH.checked_sub(d).unwrap();
    assert_eq!(show(after(Duration::from_millis(1_999))), "1970-01-01T00:00:01Z");
    assert_eq!(show(before(Duration::from_millis(500))), "1969-12-31T23:59:59Z");
    assert_eq!(show(before(Duration::from_secs(1))), "1969-12-31T23:59:59Z");
    assert_eq!(show(after(Duration::from_secs(1_768_469_400))), "2026-01-15T09:30:00Z");
}

#[test]
fn the_month_names_the_file() {
    let time = UtcTime::from_unix_seconds(1_768_469_400);
    assert_eq!(time.month(), Month { year: 2026, month: 1 });
    assert_eq!(time.month().to_string(), "2026-01");
    assert_eq!(Month { year: 812, month: 11 }.to_string(), "0812-11");
}
