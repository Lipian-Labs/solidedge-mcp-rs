// SPDX-License-Identifier: MIT OR Apache-2.0
//! UTC calendar time for the audit log, from [`SystemTime`] with no time-zone crate: the ISO 8601
//! timestamp of each line (`2026-01-15T09:30:00Z`) and the month that names the file.
//!
//! The date is H. Hinnant's `civil_from_days` (proleptic Gregorian calendar). Times are clamped
//! to the years 0000 to 9999, so no step comes near the limits of `i64` and every year prints in
//! four digits.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds in a day.
const SECS_PER_DAY: i64 = 86_400;
/// Seconds in an hour.
const SECS_PER_HOUR: i64 = 3_600;
/// Seconds in a minute.
const SECS_PER_MINUTE: i64 = 60;
/// 0000-01-01T00:00:00Z in seconds since the Unix epoch: the earliest time shown.
const MIN_SECS: i64 = -62_167_219_200;
/// 9999-12-31T23:59:59Z in seconds since the Unix epoch: the latest time shown.
const MAX_SECS: i64 = 253_402_300_799;

/// A UTC month, the part of the time that names the log file; shown as `2026-01`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Month {
    /// The year, 0 to 9999.
    pub(crate) year: i64,
    /// The month, 1 to 12.
    pub(crate) month: i64,
}

impl fmt::Display for Month {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

/// A UTC time to the second; shown as `2026-01-15T09:30:00Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UtcTime {
    year_month: Month,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
}

impl UtcTime {
    /// The UTC time of `time`, to the second (rounded towards the past), clamped to the years
    /// 0000 to 9999.
    pub(crate) fn from_system(time: SystemTime) -> Self {
        Self::from_unix_seconds(unix_seconds(time))
    }

    /// The UTC time `seconds` after the Unix epoch, clamped to the years 0000 to 9999.
    // The value is clamped first, and every step divides or takes a remainder by a positive
    // constant or adds numbers of a few digits, so nothing can overflow.
    #[allow(clippy::arithmetic_side_effects)]
    fn from_unix_seconds(seconds: i64) -> Self {
        let seconds = seconds.clamp(MIN_SECS, MAX_SECS);
        let days = seconds.div_euclid(SECS_PER_DAY);
        let of_day = seconds.rem_euclid(SECS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Self {
            year_month: Month { year, month },
            day,
            hour: of_day / SECS_PER_HOUR,
            minute: of_day % SECS_PER_HOUR / SECS_PER_MINUTE,
            second: of_day % SECS_PER_MINUTE,
        }
    }

    /// The month, which names the log file.
    pub(crate) fn month(&self) -> Month {
        self.year_month
    }
}

impl fmt::Display for UtcTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}-{:02}T{:02}:{:02}:{:02}Z",
            self.year_month, self.day, self.hour, self.minute, self.second
        )
    }
}

/// Whole seconds since the Unix epoch, rounded towards the past (half a second before the epoch
/// is -1), saturating at the ends of `i64`.
fn unix_seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            let whole = before.as_secs().saturating_add(u64::from(before.subsec_nanos() > 0));
            i64::try_from(whole).map_or(i64::MIN, i64::wrapping_neg)
        }
    }
}

/// The date `(year, month, day)` of a day number since 1970-01-01 (H. Hinnant's
/// `civil_from_days`).
// Callers keep the day within the years 0000 to 9999, so no step can overflow `i64`.
#[allow(clippy::arithmetic_side_effects)]
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests;
