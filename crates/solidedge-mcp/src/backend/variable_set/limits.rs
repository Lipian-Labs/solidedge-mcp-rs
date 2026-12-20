// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit `se_variable_set` puts on a variable: a range (a lower end, an upper end or both,
//! each allowed or not) or a list of allowed values; or it removes the limit. With the checks
//! that need no Solid Edge.
//!
//! Measured on Solid Edge 2026 on a variable: the numbers of a limit are in database units
//! (metres, radians, or the plain number of a variable without a unit). A range goes with a
//! condition of bit flags ([`ABOVE_LOW`], [`FROM_LOW`], [`BELOW_HIGH`], [`TO_HIGH`]); only one
//! flag of each end is sent, and with one end only the unused number is sent as 0. A range with
//! its low end above its high end is taken, read back mangled and limits nothing, so `min` must
//! be below `max` ([`LimitAsk::new`]). A range that does not hold the variable's value is taken
//! too and silently widened to hold it, and a list that leaves the value out is taken and the
//! value stays, so both are refused here ([`LimitAsk::holds_change`], and before the call for an
//! existing value). An edit to a value outside the limit raises no error and keeps the old
//! value, so a value is checked against the present limit first ([`LimitBlock::Outside`]). A
//! variable holds one limit at a time: a range replaces a list and the other way round. A named
//! dimension has no limit members. What the limit step found and did is in `done`.

use super::{Change, UNITS_ANGLE, UNITS_DISTANCE, ValueUnits, check_number};
use crate::backend::constraints::VALUE_TOLERANCE;
use crate::backend::modeling::Units;

mod done;

pub use done::{HeldBack, LimitBlock, LimitDone, LimitPut, LimitState};

/// Condition flag: above the low end, the end itself not allowed.
pub const ABOVE_LOW: i64 = 1;
/// Condition flag: at or above the low end.
pub const FROM_LOW: i64 = 2;
/// Condition flag: below the high end, the end itself not allowed.
pub const BELOW_HIGH: i64 = 4;
/// Condition flag: at or below the high end.
pub const TO_HIGH: i64 = 8;
/// The condition a variable with a list reads back as its range; never sent.
pub const LIST_CONDITION: i64 = 16;
/// The most values of a list.
pub const MAX_ALLOWED: usize = 64;
/// Numbers are shown rounded to this many parts of their unit (six decimals).
const SHOWN_PARTS: f64 = 1e6;

/// `value` in `units` as the database holds it: metres for a distance, radians for an angle,
/// the number itself without a unit.
#[must_use]
pub fn database(units: ValueUnits, value: f64) -> f64 {
    match units {
        ValueUnits::Inch => value * Units::Inch.metres(),
        ValueUnits::Millimetre => value * Units::Millimetre.metres(),
        ValueUnits::Degree => value.to_radians(),
        ValueUnits::Scalar => value,
    }
}

/// A database value in `units`, as text: `1 in`, `12.5 deg`, `4`; rounded to six decimals.
#[must_use]
pub fn shown(units: ValueUnits, stored: f64) -> String {
    let given = match units {
        ValueUnits::Inch => stored / Units::Inch.metres(),
        ValueUnits::Millimetre => stored / Units::Millimetre.metres(),
        ValueUnits::Degree => stored.to_degrees(),
        ValueUnits::Scalar => stored,
    };
    units.text((given * SHOWN_PARTS).round() / SHOWN_PARTS)
}

/// The unit numbers of an entry of units type `units` are shown in: `asked` when it suits the
/// entry, else inches for a distance, degrees for an angle and none for the rest.
#[must_use]
pub fn shown_units(asked: Option<ValueUnits>, units: Option<i64>) -> ValueUnits {
    if let Some(asked) = asked
        && units.is_none_or(|u| asked.fits(u))
    {
        return asked;
    }
    match units {
        Some(UNITS_DISTANCE) => ValueUnits::Inch,
        Some(UNITS_ANGLE) => ValueUnits::Degree,
        _ => ValueUnits::Scalar,
    }
}

/// Whether two database values are the same within [`VALUE_TOLERANCE`].
fn same_value(a: f64, b: f64) -> bool {
    (a - b).abs() <= VALUE_TOLERANCE
}

/// One end of a range, in database units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct End {
    /// Where it is.
    pub value: f64,
    /// Whether the end itself is left out.
    pub exclusive: bool,
}

impl End {
    /// Whether `value` is allowed by this end as the low end.
    fn admits_as_low(self, value: f64) -> bool {
        if same_value(value, self.value) { !self.exclusive } else { value > self.value }
    }

    /// Whether `value` is allowed by this end as the high end.
    fn admits_as_high(self, value: f64) -> bool {
        if same_value(value, self.value) { !self.exclusive } else { value < self.value }
    }

    fn same(self, other: Self) -> bool {
        self.exclusive == other.exclusive && same_value(self.value, other.value)
    }
}

/// A range: one end or both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Range {
    /// A lower end only.
    Low(End),
    /// An upper end only.
    High(End),
    /// Both ends, the low one first.
    Both(End, End),
}

impl Range {
    /// The low end and the high end, when there is one.
    #[must_use]
    pub fn ends(self) -> (Option<End>, Option<End>) {
        match self {
            Self::Low(low) => (Some(low), None),
            Self::High(high) => (None, Some(high)),
            Self::Both(low, high) => (Some(low), Some(high)),
        }
    }

    /// The condition sent: the flag of the low end and that of the high end.
    #[must_use]
    pub fn condition(self) -> i64 {
        let (low, high) = self.ends();
        let low = low.map_or(0, |e| if e.exclusive { ABOVE_LOW } else { FROM_LOW });
        let high = high.map_or(0, |e| if e.exclusive { BELOW_HIGH } else { TO_HIGH });
        low | high
    }

    /// The three numbers sent: the low end, the condition and the high end, 0 for an end the
    /// range does not have.
    #[must_use]
    pub fn values(self) -> (f64, i64, f64) {
        let (low, high) = self.ends();
        (low.map_or(0.0, |e| e.value), self.condition(), high.map_or(0.0, |e| e.value))
    }

    /// The range read back as `(low, condition, high)`; `None` when the condition holds no
    /// range (0, or the condition of a list). Of the two flags of one end, the allowing one
    /// wins, as measured.
    #[must_use]
    pub fn from_values(low: f64, condition: i64, high: f64) -> Option<Self> {
        if condition & LIST_CONDITION != 0 {
            return None;
        }
        let end = |value, (allowing, excluding): (i64, i64)| match condition {
            c if c & allowing != 0 => Some(End { value, exclusive: false }),
            c if c & excluding != 0 => Some(End { value, exclusive: true }),
            _ => None,
        };
        match (end(low, (FROM_LOW, ABOVE_LOW)), end(high, (TO_HIGH, BELOW_HIGH))) {
            (Some(low), Some(high)) => Some(Self::Both(low, high)),
            (Some(low), None) => Some(Self::Low(low)),
            (None, Some(high)) => Some(Self::High(high)),
            (None, None) => None,
        }
    }

    fn holds(self, value: f64) -> bool {
        let (low, high) = self.ends();
        low.is_none_or(|e| e.admits_as_low(value)) && high.is_none_or(|e| e.admits_as_high(value))
    }

    fn same(self, other: Self) -> bool {
        let same_end = |a: Option<End>, b: Option<End>| match (a, b) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        let ((low, high), (other_low, other_high)) = (self.ends(), other.ends());
        same_end(low, other_low) && same_end(high, other_high)
    }

    /// In words, in `units`: `1 in to 3 in (both allowed)`, `more than 1 in`, `at most 3 in`.
    #[must_use]
    pub fn words(self, units: ValueUnits) -> String {
        let at = |e: End| shown(units, e.value);
        match self {
            Self::Low(low) if low.exclusive => format!("more than {}", at(low)),
            Self::Low(low) => format!("at least {}", at(low)),
            Self::High(high) if high.exclusive => format!("less than {}", at(high)),
            Self::High(high) => format!("at most {}", at(high)),
            Self::Both(low, high) => {
                let which = match (low.exclusive, high.exclusive) {
                    (false, false) => "both allowed".to_owned(),
                    (true, true) => "neither end allowed".to_owned(),
                    (false, true) => format!("{} allowed, {} not", at(low), at(high)),
                    (true, false) => format!("{} not allowed, {} allowed", at(low), at(high)),
                };
                format!("{} to {} ({which})", at(low), at(high))
            }
        }
    }
}

/// A limit, in database units.
#[derive(Debug, Clone, PartialEq)]
pub enum Limit {
    /// A range.
    Range(Range),
    /// The allowed values.
    Allowed(Vec<f64>),
}

impl Limit {
    /// Whether the limit lets the entry hold `value` (database units); a value of the list
    /// within [`VALUE_TOLERANCE`] counts.
    #[must_use]
    pub fn holds(&self, value: f64) -> bool {
        match self {
            Self::Range(range) => range.holds(value),
            Self::Allowed(values) => values.iter().any(|v| same_value(*v, value)),
        }
    }

    /// Whether `other` is the same limit within [`VALUE_TOLERANCE`]; a list in any order.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Range(a), Self::Range(b)) => a.same(*b),
            (Self::Allowed(a), Self::Allowed(b)) => {
                a.len() == b.len() && a.iter().all(|v| b.iter().any(|w| same_value(*v, *w)))
            }
            _ => false,
        }
    }

    /// In words, in `units`: a range as [`Range::words`] says it, a list as `the values 1 in,
    /// 2 in`.
    #[must_use]
    pub fn words(&self, units: ValueUnits) -> String {
        match self {
            Self::Range(range) => format!("the range {}", range.words(units)),
            Self::Allowed(values) => format!("the values {}", list_words(values, units)),
        }
    }
}

/// The values of a list in `units`, separated by commas.
#[must_use]
pub fn list_words(values: &[f64], units: ValueUnits) -> String {
    values.iter().map(|v| shown(units, *v)).collect::<Vec<_>>().join(", ")
}

/// The limit arguments as given, in the unit of the request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LimitGiven {
    /// The lower end.
    pub min: Option<f64>,
    /// The upper end.
    pub max: Option<f64>,
    /// Whether the lower end itself is left out.
    pub min_exclusive: Option<bool>,
    /// Whether the upper end itself is left out.
    pub max_exclusive: Option<bool>,
    /// The allowed values.
    pub allowed: Option<Vec<f64>>,
    /// Remove the limit.
    pub clear: bool,
}

impl LimitGiven {
    fn asks_range(&self) -> bool {
        self.min.is_some()
            || self.max.is_some()
            || self.min_exclusive.is_some()
            || self.max_exclusive.is_some()
    }
}

/// What is asked of the limit.
#[derive(Debug, Clone, PartialEq)]
pub enum LimitAsk {
    /// Put this limit.
    Put {
        /// The limit, in database units.
        limit: Limit,
        /// The unit its numbers were given in.
        units: ValueUnits,
    },
    /// Remove the limit, whichever it is.
    Clear,
}

impl LimitAsk {
    /// The checked limit of `given`, its numbers in `units`; `None` when none is asked. A
    /// range, a list and `clear_limit` exclude each other; a range has `min`, `max` or both,
    /// `min` below `max`, and each `*_exclusive` goes with its end; a list holds 1 to
    /// [`MAX_ALLOWED`] different values; every number is finite and of a size `value` takes.
    ///
    /// # Errors
    ///
    /// A sentence naming what is wrong.
    pub fn new(given: &LimitGiven, units: Option<ValueUnits>) -> Result<Option<Self>, String> {
        let asked = [given.asks_range(), given.allowed.is_some(), given.clear];
        if asked.iter().filter(|a| **a).count() > 1 {
            return Err("Give one limit: a range (`min`, `max`), `allowed`, or `clear_limit: \
                        true`; a variable holds one limit at a time."
                .to_owned());
        }
        if given.clear {
            return Ok(Some(Self::Clear));
        }
        let limit = match (&given.allowed, given.asks_range()) {
            (Some(values), _) => Some(allowed(values, units)?),
            (None, true) => Some(range(given, units)?),
            (None, false) => None,
        };
        Ok(limit.zip(units).map(|(limit, units)| Self::Put { limit, units }))
    }

    /// Whether the limit holds the value `change` sets; a formula's value is checked after
    /// the change, before the limit is sent.
    ///
    /// # Errors
    ///
    /// A sentence saying the limit does not hold the value.
    pub fn holds_change(&self, change: &Change) -> Result<(), String> {
        let (Self::Put { limit, .. }, Change::Value { value, units }) = (self, change) else {
            return Ok(());
        };
        if limit.holds(database(*units, *value)) {
            return Ok(());
        }
        Err(format!(
            "The limit asked, {}, does not hold the value {}; Solid Edge would {}. Give a limit \
             that holds the value.",
            limit.words(*units),
            units.text(*value),
            ignored_words(limit)
        ))
    }
}

/// What Solid Edge does with a limit that does not hold the entry's value, in words.
#[must_use]
pub fn ignored_words(limit: &Limit) -> &'static str {
    match limit {
        Limit::Range(_) => "take the range and silently widen it to hold the value",
        Limit::Allowed(_) => "take the list and leave the value outside it",
    }
}

/// The units a limit's numbers need.
fn needs_units(units: Option<ValueUnits>) -> Result<ValueUnits, String> {
    units.ok_or_else(|| {
        "`min`, `max` and `allowed` need `units` to say what the numbers are: \"in\", \"mm\", \
         \"deg\" or \"none\"."
            .to_owned()
    })
}

/// One end as given, `(value, exclusive)`; `what` is `min` or `max`.
fn end_of(
    (value, exclusive): (Option<f64>, Option<bool>),
    what: &str,
) -> Result<Option<(f64, bool)>, String> {
    match (value, exclusive) {
        (None, Some(_)) => Err(format!("`{what}_exclusive` goes with `{what}`; give `{what}`.")),
        (None, None) => Ok(None),
        (Some(value), exclusive) => Ok(Some((value, exclusive.unwrap_or(false)))),
    }
}

/// The checked range of `given`.
fn range(given: &LimitGiven, units: Option<ValueUnits>) -> Result<Limit, String> {
    let low = end_of((given.min, given.min_exclusive), "min")?;
    let high = end_of((given.max, given.max_exclusive), "max")?;
    let units = needs_units(units)?;
    let stored = |end: Option<(f64, bool)>, what: &str| -> Result<Option<End>, String> {
        end.map(|(value, exclusive)| {
            check_number(what, value, units)?;
            Ok(End { value: database(units, value), exclusive })
        })
        .transpose()
    };
    let range = match (stored(low, "`min`")?, stored(high, "`max`")?) {
        (Some(low), Some(high)) if low.value >= high.value => {
            return Err(format!(
                "`min` ({}) must be below `max` ({}); Solid Edge takes a range the wrong way \
                 round and then limits nothing.",
                shown(units, low.value),
                shown(units, high.value)
            ));
        }
        (Some(low), Some(high)) => Range::Both(low, high),
        (Some(low), None) => Range::Low(low),
        (None, Some(high)) => Range::High(high),
        (None, None) => return Err("Give `min`, `max` or both for a range.".to_owned()),
    };
    Ok(Limit::Range(range))
}

/// The checked list of `values`.
fn allowed(values: &[f64], units: Option<ValueUnits>) -> Result<Limit, String> {
    if values.is_empty() {
        return Err("`allowed` is empty; give at least one value, or `clear_limit: true` to \
                    remove the limit."
            .to_owned());
    }
    if values.len() > MAX_ALLOWED {
        return Err(format!("`allowed` holds {} values; at most {MAX_ALLOWED}.", values.len()));
    }
    let units = needs_units(units)?;
    let mut stored: Vec<f64> = Vec::new();
    for (at, value) in values.iter().enumerate() {
        check_number(&format!("`allowed` entry {}", at.saturating_add(1)), *value, units)?;
        let value = database(units, *value);
        if stored.iter().any(|v| same_value(*v, value)) {
            return Err(format!("`allowed` holds {} twice.", shown(units, value)));
        }
        stored.push(value);
    }
    Ok(Limit::Allowed(stored))
}

#[cfg(test)]
mod tests;
