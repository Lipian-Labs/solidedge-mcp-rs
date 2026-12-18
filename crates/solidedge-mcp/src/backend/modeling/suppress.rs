// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_feature_suppress` (offered only in `full` mode), with the checks that
//! need no Solid Edge.
//!
//! # Suppressing a feature
//!
//! Every feature of a part has a suppress variable, an entry of the document's variable table
//! that Solid Edge creates the first time it is asked for. Its value 1 suppresses the feature
//! and 0 brings it back; a formula on it makes the feature follow other variables, so one
//! model can switch features on and off from its variable table.
//!
//! A request sets exactly one thing ([`SuppressChange`]): the state by hand, a formula, or no
//! formula. The state is refused for a variable that has a formula, because Solid Edge would
//! take the value and silently remove the formula. Before a formula is sent, the table's names
//! and formulas are read and a loop is refused with its path, as `se_variable_set` does.

use super::{DocId, VolumeAccuracy};
use crate::backend::features::FeatureStatus;
use crate::backend::formula::{self, FormulaRefusal};
use crate::backend::variable_set::{EntryState, Scan};

/// The longest feature name taken, in characters.
pub const MAX_FEATURE_NAME_CHARS: usize = 128;
/// The value of a suppress variable whose feature is suppressed.
pub const SUPPRESSED_VALUE: f64 = 1.0;
/// The value of a suppress variable whose feature is present.
pub const PRESENT_VALUE: f64 = 0.0;

/// What `se_feature_suppress` sets on the feature's suppress variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuppressChange {
    /// The state by hand: suppressed when true.
    State(bool),
    /// A formula, trimmed: the feature is suppressed when it gives 1, present when 0.
    Formula(String),
    /// No formula; the present state stays.
    ClearFormula,
}

impl SuppressChange {
    /// The change a `formula` argument asks for: a blank one clears the formula.
    #[must_use]
    pub fn formula(text: &str) -> Self {
        let trimmed = text.trim();
        if trimmed.is_empty() { Self::ClearFormula } else { Self::Formula(trimmed.to_owned()) }
    }

    /// The number sent for a state: [`SUPPRESSED_VALUE`] or [`PRESENT_VALUE`]. Solid Edge
    /// rounds any other number to one of them, so no other is ever sent.
    #[must_use]
    pub fn state_value(suppressed: bool) -> f64 {
        if suppressed { SUPPRESSED_VALUE } else { PRESENT_VALUE }
    }
}

/// A checked `se_feature_suppress` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuppressSpec {
    /// The document.
    pub document: DocId,
    /// The feature's name, trimmed; compared whole, ignoring case.
    pub feature: String,
    /// What to set.
    pub change: SuppressChange,
    /// A new name for the suppress variable, when asked for.
    pub rename: Option<String>,
}

impl SuppressSpec {
    /// A checked request without a new name.
    ///
    /// # Errors
    ///
    /// A sentence naming what is wrong.
    pub fn new(document: DocId, feature: &str, change: SuppressChange) -> Result<Self, String> {
        let feature = feature.trim();
        let count = feature.chars().count();
        if count == 0 || count > MAX_FEATURE_NAME_CHARS || feature.chars().any(char::is_control) {
            return Err(format!(
                "`feature` must be a feature's name as se_features prints it, like Hole_1, at \
                 most {MAX_FEATURE_NAME_CHARS} characters."
            ));
        }
        if let SuppressChange::Formula(f) = &change {
            formula::check_formula(f, "formula")?;
        }
        Ok(Self { document, feature: feature.to_owned(), change, rename: None })
    }

    /// The same request, renaming the suppress variable to `name` when given.
    ///
    /// # Errors
    ///
    /// A sentence naming what is wrong with the name, or that the formula uses it.
    pub fn renamed(mut self, name: Option<&str>) -> Result<Self, String> {
        let Some(name) = name.map(str::trim) else { return Ok(self) };
        formula::check_name(name, "name")?;
        if let SuppressChange::Formula(f) = &self.change
            && formula::names_used(f).iter().any(|u| formula::same(u, name))
        {
            return Err(format!(
                "The formula uses {name}, the name asked for the suppress variable itself; a \
                 variable cannot follow itself."
            ));
        }
        self.rename = Some(name.to_owned());
        Ok(self)
    }
}

/// What a feature answers about its suppression; `None` fields are unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FeatureState {
    /// Its `Suppress` flag.
    pub suppressed: Option<bool>,
    /// Its `Status`.
    pub status: Option<FeatureStatus>,
}

impl FeatureState {
    /// Whether the feature is suppressed, by its flag or else its status; `None` when neither
    /// answered.
    #[must_use]
    pub fn is_suppressed(&self) -> Option<bool> {
        self.suppressed.or_else(|| self.status.map(|s| s == FeatureStatus::Suppressed))
    }
}

/// Whether a feature of `status` is in trouble: neither computed without trouble nor
/// suppressed.
#[must_use]
pub fn in_trouble(status: FeatureStatus) -> bool {
    !matches!(status, FeatureStatus::Ok | FeatureStatus::Suppressed)
}

/// A feature in trouble after a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Troubled {
    /// Its name.
    pub name: String,
    /// Its status.
    pub status: FeatureStatus,
}

/// Why nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuppressRefusal {
    /// The suppress variable has this formula; a state by hand would silently remove it.
    HasFormula(String),
    /// The formula would close this loop (found by this server; nothing was sent).
    Loop(Vec<String>),
    /// The new name belongs to this other entry of the variable table.
    NameTaken(String),
    /// The variable table was read only in part, so whether this new name is free is unknown.
    NameUnchecked(String),
    /// Solid Edge refused the formula; it keeps the old one.
    SolidEdge(FormulaRefusal),
}

/// What followed a change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SuppressResult {
    /// The feature re-read.
    pub after: FeatureState,
    /// The suppress variable re-read.
    pub variable: Option<EntryState>,
    /// The entries its formula uses, re-read (a bounded number of them).
    pub uses: Vec<EntryState>,
    /// How many more names the formula uses that were not re-read.
    pub more_uses: usize,
    /// Why Solid Edge refused the new name, when it did; the change itself stays.
    pub rename_refused: Option<String>,
    /// The body's volume before, in cubic metres; `None` with no body.
    pub volume_before: Option<f64>,
    /// And after.
    pub volume_after: Option<f64>,
    /// How the two volumes were read: approximate when either was.
    pub volume_accuracy: VolumeAccuracy,
    /// The features that are now neither OK nor suppressed.
    pub troubled: Vec<Troubled>,
    /// Whether the feature list was read.
    pub features_read: bool,
}

/// What `se_feature_suppress` did.
#[derive(Debug, Clone, PartialEq)]
pub struct SuppressDone {
    /// The feature's name as the model spells it.
    pub feature: String,
    /// The suppress variable's name before the call.
    pub variable: String,
    /// The feature before the change.
    pub before: FeatureState,
    /// How much of the variable table the loop check read.
    pub scan: Scan,
    /// What followed, or why nothing changed.
    pub outcome: Result<SuppressResult, SuppressRefusal>,
}

#[cfg(test)]
mod tests;
