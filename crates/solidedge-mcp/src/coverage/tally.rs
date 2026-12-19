// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Tally`]: the counts of the coverage report, added up one member at a time. Counts only:
//! no member or type name is kept.

use std::collections::BTreeMap;

use se_index::db::{META_BUILT_AT, META_SOLID_EDGE_VERSION, MemberDetail, WalkSkipped};

use super::set::{SetCounts, SetVerdict};
use super::verdict::{ParamReason, Refusal, Verdict, is_writable_property, mode_allows};
use crate::mode::Mode;

/// The modes the report counts `se_call` methods for, in order.
pub const MODES: [Mode; 3] = [Mode::ReadOnly, Mode::Engineer, Mode::Full];

/// How many members got each verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts(BTreeMap<Verdict, u64>);

impl Counts {
    /// Counts one member with `verdict`.
    pub fn add(&mut self, verdict: Verdict) {
        let slot = self.0.entry(verdict).or_insert(0);
        *slot = slot.saturating_add(1);
    }

    /// How many members got `verdict`.
    #[must_use]
    pub fn get(&self, verdict: Verdict) -> u64 {
        self.0.get(&verdict).copied().unwrap_or(0)
    }

    /// How many members were counted.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.0.values().fold(0, |sum, n| sum.saturating_add(*n))
    }

    /// How many members neither tool reaches.
    #[must_use]
    pub fn refused(&self) -> u64 {
        self.total().saturating_sub(self.get(Verdict::Get)).saturating_sub(self.get(Verdict::Call))
    }

    /// How many members have a parameter whose type cannot be passed, for any reason.
    #[must_use]
    pub fn parameters(&self) -> u64 {
        let parameter = |v: &Verdict| matches!(v, Verdict::Refused(Refusal::Parameter(_)));
        self.0.iter().filter(|(v, _)| parameter(v)).fold(0, |sum, (_, n)| sum.saturating_add(*n))
    }

    /// How many members have a parameter refused for `reason`.
    #[must_use]
    pub fn parameter(&self, reason: ParamReason) -> u64 {
        self.get(Verdict::Refused(Refusal::Parameter(reason)))
    }
}

/// How many methods `se_call` reaches in each mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModeCounts {
    /// In `readonly` mode.
    pub readonly: u64,
    /// In `engineer` mode.
    pub engineer: u64,
    /// In `full` mode.
    pub full: u64,
}

impl ModeCounts {
    /// The count of `mode`.
    #[must_use]
    pub fn get(&self, mode: Mode) -> u64 {
        match mode {
            Mode::ReadOnly => self.readonly,
            Mode::Engineer => self.engineer,
            Mode::Full => self.full,
        }
    }

    fn add(&mut self, mode: Mode) {
        let slot = match mode {
            Mode::ReadOnly => &mut self.readonly,
            Mode::Engineer => &mut self.engineer,
            Mode::Full => &mut self.full,
        };
        *slot = slot.saturating_add(1);
    }
}

/// Where the index came from, from its `meta` table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance {
    /// The Solid Edge version, when the index records one.
    pub solid_edge_version: Option<String>,
    /// The date the index was built (`YYYY-MM-DD`), when it records one.
    pub built_on: Option<String>,
}

impl Provenance {
    /// The provenance in `meta`, the key and value pairs of the index's `meta` table.
    #[must_use]
    pub fn from_meta(meta: &[(String, String)]) -> Self {
        let value = |key: &str| {
            meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
        };
        let date = |v: &str| v.split('T').next().unwrap_or(v).to_owned();
        Self {
            solid_edge_version: value(META_SOLID_EDGE_VERSION).map(str::to_owned),
            built_on: value(META_BUILT_AT).map(date),
        }
    }

    /// The line under a report's title: the index's version and build date.
    #[must_use]
    pub fn line(&self) -> String {
        match (&self.solid_edge_version, &self.built_on) {
            (Some(version), Some(date)) => format!("Index: Solid Edge {version}, built {date}."),
            (Some(version), None) => format!("Index: Solid Edge {version}."),
            (None, Some(date)) => format!("Index built {date}."),
            (None, None) => "The index records no version or build date.".to_owned(),
        }
    }
}

/// Everything the coverage report counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tally {
    /// Where the index came from.
    pub provenance: Provenance,
    /// Verdicts over every member counted.
    pub totals: Counts,
    /// Verdicts per library, by library name.
    pub libraries: BTreeMap<String, Counts>,
    /// Properties that can be written.
    pub writable_properties: u64,
    /// What `se_set` does with the properties that can be written.
    pub set: SetCounts,
    /// Methods `se_call` reaches, per mode.
    pub call_modes: ModeCounts,
    /// What the walk of the index counted but did not judge.
    pub skipped: WalkSkipped,
}

impl Tally {
    /// An empty tally of an index with `provenance`.
    #[must_use]
    pub fn new(provenance: Provenance) -> Self {
        Self { provenance, ..Self::default() }
    }

    /// Counts `detail`, judged `verdict`.
    pub fn add(&mut self, detail: &MemberDetail, verdict: Verdict) {
        self.totals.add(verdict);
        self.libraries.entry(detail.library.clone()).or_default().add(verdict);
        if is_writable_property(detail) {
            self.writable_properties = self.writable_properties.saturating_add(1);
        }
        if verdict == Verdict::Call {
            for mode in MODES.into_iter().filter(|mode| mode_allows(*mode, &detail.name)) {
                self.call_modes.add(mode);
            }
        }
    }

    /// Counts a writable property `se_set` judged `verdict`.
    pub fn add_set(&mut self, verdict: SetVerdict) {
        self.set.add(verdict);
    }
}

#[cfg(test)]
mod tests;
