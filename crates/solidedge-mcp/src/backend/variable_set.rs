// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_variable_set` (offered only in `full` mode) and of the names and
//! formulas `se_sketch` gives its dimensions, with the checks that need no Solid Edge.
//!
//! # Setting a variable
//!
//! The document is one `se_part_new` created. A name the variable table does not have is added
//! (`Variables.Add`); an existing one, variable or named dimension, is edited
//! (`Variables.Edit`). A value is sent as text with its unit (`3 in`), the form `Add` was
//! measured with; a value for an entry that has a formula is refused, because Solid Edge
//! accepts it and changes nothing. Before a formula is sent, the table's names and formulas are
//! read (at most [`MAX_SCAN`] entries) and a loop is refused with its path
//! ([`formula::find_loop`]). The exposure and the comment of an existing entry are in
//! [`marks`], its range or list of allowed values in [`limits`]; a request may set only those
//! ([`Change::Keep`]).
//!
//! # Naming dimensions
//!
//! `se_sketch` takes names, and optionally formulas, for the length of a line, the diameter of
//! a circle and the radius of an arc it dimensions. A name the rules give no dimension (a line
//! the loop's closure fixes, the second of an equal pair) is reported as not named; the
//! closure rule prefers to leave a line unnamed ([`SketchSpec::names_length`]).

use super::constraints::{ConstraintPlan, Dimension, Ref, VALUE_TOLERANCE};
use super::formula::{self, FormulaRefusal};
use super::modeling::{
    DocId, Element, MAX_COORDINATE_M, MAX_ELEMENTS, SketchSpec, Units, VolumeAccuracy,
};

pub mod limits;
pub mod marks;

pub use limits::{HeldBack, LimitAsk, LimitBlock, LimitDone, LimitPut, LimitState};
pub use marks::{ExposeBlock, Marks, MarksDone, MarksState};

/// The most entries of the variable table read for the loop check.
pub const MAX_SCAN: usize = 1000;
/// The most entries that follow a variable directly that are re-read and listed.
pub const MAX_DEPENDENTS: usize = 20;
/// The most features whose status is checked after a change.
pub const MAX_FEATURES_CHECKED: usize = 500;
/// The largest angle value taken, in degrees.
pub const MAX_DEGREES: f64 = 360.0;
/// The largest unitless value taken.
pub const MAX_SCALAR: f64 = 1e9;
/// The units type of a distance (the type libraries' unit-type enumeration).
pub const UNITS_DISTANCE: i64 = 1;
/// The units type of an angle.
pub const UNITS_ANGLE: i64 = 2;
/// The units type of a number without a unit.
pub const UNITS_SCALAR: i64 = 58;

/// The unit of a value `se_variable_set` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueUnits {
    /// Inches.
    Inch,
    /// Millimetres.
    Millimetre,
    /// Degrees.
    Degree,
    /// No unit.
    Scalar,
}

impl ValueUnits {
    /// The word Solid Edge reads after the number: `in`, `mm`, `deg`; empty for none.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Inch => "in",
            Self::Millimetre => "mm",
            Self::Degree => "deg",
            Self::Scalar => "",
        }
    }

    /// The value as the text sent to Solid Edge: `3 in`, `2.5`.
    #[must_use]
    pub fn text(self, value: f64) -> String {
        match self {
            Self::Scalar => format!("{value}"),
            other => format!("{value} {}", other.label()),
        }
    }

    /// Whether a value in these units suits an entry of units type `units`.
    #[must_use]
    pub fn fits(self, units: i64) -> bool {
        match self {
            Self::Inch | Self::Millimetre => units == UNITS_DISTANCE,
            Self::Degree => units == UNITS_ANGLE,
            Self::Scalar => units != UNITS_DISTANCE && units != UNITS_ANGLE,
        }
    }

    /// The units type a new variable in these units gets.
    #[must_use]
    pub fn units_type(self) -> i64 {
        match self {
            Self::Inch | Self::Millimetre => UNITS_DISTANCE,
            Self::Degree => UNITS_ANGLE,
            Self::Scalar => UNITS_SCALAR,
        }
    }

    /// What a value of units type `units` takes, in words.
    #[must_use]
    pub fn wanted(units: i64) -> &'static str {
        match units {
            UNITS_DISTANCE => "\"in\" or \"mm\"",
            UNITS_ANGLE => "\"deg\"",
            _ => "\"none\"",
        }
    }
}

/// What `se_variable_set` sets.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// A formula, as given.
    Formula(String),
    /// A value in units.
    Value {
        /// The number as given.
        value: f64,
        /// Its unit.
        units: ValueUnits,
    },
    /// Neither: the value and formula stay, and only the [`Marks`] and the limit are set.
    Keep,
}

impl Change {
    /// The text sent to `Variables.Add` or `Variables.Edit`; empty for [`Change::Keep`], which
    /// sends none.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::Formula(f) => f.trim().to_owned(),
            Self::Value { value, units } => units.text(*value),
            Self::Keep => String::new(),
        }
    }
}

/// A checked `se_variable_set` request.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableSetSpec {
    /// The document.
    pub document: DocId,
    /// The name, as given.
    pub name: String,
    /// The formula or value.
    pub change: Change,
    /// What the variable is, when said: a value's unit, or the one given with a formula.
    pub units: Option<ValueUnits>,
    /// The exposure and comment to set after the change; empty when none is asked.
    pub marks: Marks,
    /// The limit to set after the change, or to clear; `None` when none is asked.
    pub limit: Option<LimitAsk>,
}

impl VariableSetSpec {
    /// A checked request.
    ///
    /// # Errors
    ///
    /// A sentence naming what is wrong.
    pub fn new(document: DocId, name: &str, change: Change) -> Result<Self, String> {
        let name = name.trim();
        formula::check_name(name, "name")?;
        match &change {
            Change::Formula(f) => {
                formula::check_formula(f, "formula")?;
                if formula::names_used(f).iter().any(|u| formula::same(u, name)) {
                    return Err(format!(
                        "The formula of {name} uses {name} itself; a variable cannot follow \
                         itself."
                    ));
                }
            }
            Change::Value { value, units } => check_number("`value`", *value, *units)?,
            Change::Keep => {}
        }
        let units = match &change {
            Change::Formula(_) | Change::Keep => None,
            Change::Value { units, .. } => Some(*units),
        };
        let name = name.to_owned();
        Ok(Self { document, name, change, units, marks: Marks::default(), limit: None })
    }

    /// The same request, also setting the exposure and comment of `marks`.
    #[must_use]
    pub fn with_marks(mut self, marks: Marks) -> Self {
        self.marks = marks;
        self
    }

    /// The same request, also setting or clearing the limit; a limit must hold the value the
    /// request sets.
    ///
    /// # Errors
    ///
    /// A sentence saying the limit does not hold the value.
    pub fn with_limit(mut self, limit: Option<LimitAsk>) -> Result<Self, String> {
        if let Some(limit) = &limit {
            limit.holds_change(&self.change)?;
        }
        self.limit = limit;
        Ok(self)
    }

    /// The same request, its formula giving a variable in `units`.
    #[must_use]
    pub fn with_units(mut self, units: Option<ValueUnits>) -> Self {
        self.units = units.or(self.units);
        self
    }

    /// The units type `Variables.Add` gets: without one Solid Edge takes every new variable
    /// for a distance, so `4` becomes 4 inches and `30 deg` is refused.
    #[must_use]
    pub fn new_units_type(&self) -> i64 {
        self.units.map_or(UNITS_DISTANCE, ValueUnits::units_type)
    }
}

/// Whether `value` in `units` is a finite number of a size a variable takes; `what` names the
/// argument in the sentence, in backticks.
fn check_number(what: &str, value: f64, units: ValueUnits) -> Result<(), String> {
    let (size, most, limit) = match units {
        ValueUnits::Inch => (value * Units::Inch.metres(), MAX_COORDINATE_M, "m"),
        ValueUnits::Millimetre => (value * Units::Millimetre.metres(), MAX_COORDINATE_M, "m"),
        ValueUnits::Degree => (value, MAX_DEGREES, "degrees"),
        ValueUnits::Scalar => (value, MAX_SCALAR, "(no unit)"),
    };
    if !value.is_finite() || size.abs() > most {
        return Err(format!("{what} is {value}; give a finite number of at most {most} {limit}."));
    }
    Ok(())
}

/// Whether the name was new or existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetAction {
    /// Added with `Variables.Add`.
    Added,
    /// Edited with `Variables.Edit`.
    Edited,
}

/// One entry of the variable table as re-read; `None` fields are unknown.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryState {
    /// Its name.
    pub name: String,
    /// Its value, in internal units (metres, radians).
    pub value: Option<f64>,
    /// Its formula; empty when it has none.
    pub formula: Option<String>,
    /// Its units type.
    pub units: Option<i64>,
}

/// How much of the variable table the loop check read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    /// How many entries were read.
    pub read: usize,
    /// How many the table has, when known.
    pub total: Option<usize>,
    /// Whether the table's query answered, so dimensions were read too.
    pub dimensions: bool,
}

impl Scan {
    /// Whether some entries were not read, so the loop check was partial.
    #[must_use]
    pub fn partial(&self) -> bool {
        !self.dimensions || self.total.is_none_or(|t| self.read < t)
    }
}

/// Why nothing was changed.
#[derive(Debug, Clone, PartialEq)]
pub enum VariableRefusal {
    /// The formula would close this loop (found by this server; nothing was sent).
    Loop(Vec<String>),
    /// The entry has this formula, so a value would change nothing.
    HasFormula(String),
    /// The entry is of units type `units`, which the value's unit does not suit.
    Units(i64),
    /// Solid Edge refused; it keeps the old formula.
    SolidEdge(FormulaRefusal),
    /// The table has no entry of the name, and no formula or value was given to add one
    /// ([`Change::Keep`]).
    NotThere,
    /// The entry cannot be exposed as asked (found by this server; nothing was sent).
    Exposure(ExposeBlock),
    /// The value is outside the entry's limit, or the limit asked cannot be put (found by this
    /// server; nothing was sent).
    Limit(LimitBlock),
}

/// What followed a change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SetResult {
    /// The entry re-read.
    pub entry: Option<EntryState>,
    /// The entries whose formulas use it directly, re-read (at most [`MAX_DEPENDENTS`]).
    pub dependents: Vec<EntryState>,
    /// How many more there are.
    pub more_dependents: usize,
    /// The body's volume before, in cubic metres, when there is a body.
    pub volume_before: Option<f64>,
    /// And after.
    pub volume_after: Option<f64>,
    /// How the two volumes were read: approximate when either was.
    pub volume_accuracy: VolumeAccuracy,
    /// The names of the features whose status is failed.
    pub failed: Vec<String>,
    /// Whether the feature list was read.
    pub features_read: bool,
    /// How setting the exposure and comment went; `None` when none was asked.
    pub marks: Option<MarksDone>,
    /// The limit asked and the limit read back; `None` when none was asked and the entry was
    /// not found again.
    pub limit: Option<LimitDone>,
    /// The entry and the dependents re-read that their limit held back.
    pub held: Vec<HeldBack>,
}

/// What `se_variable_set` did.
#[derive(Debug, Clone, PartialEq)]
pub struct VariableSetDone {
    /// The name, as the table spells it when it existed.
    pub name: String,
    /// Added or edited.
    pub action: SetAction,
    /// How much of the table the loop check read.
    pub scan: Scan,
    /// What followed, or why nothing changed.
    pub outcome: Result<SetResult, VariableRefusal>,
}

/// What a dimension name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    /// The length of a line.
    Length,
    /// The diameter of a circle.
    Diameter,
    /// The radius of an arc.
    Radius,
}

impl NameKind {
    /// `length`, `diameter` or `radius`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Length => "length",
            Self::Diameter => "diameter",
            Self::Radius => "radius",
        }
    }

    fn element_word(self) -> &'static str {
        match self {
            Self::Length => "a line",
            Self::Diameter => "a circle",
            Self::Radius => "an arc",
        }
    }

    fn suits(self, element: &Element) -> bool {
        matches!(
            (self, element),
            (Self::Length, Element::Line { .. })
                | (Self::Diameter, Element::Circle { .. })
                | (Self::Radius, Element::Arc { .. })
        )
    }
}

/// A name (and formula) for one of a sketch's dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DimensionName {
    /// The element, 0-based.
    pub element: usize,
    /// What of it.
    pub kind: NameKind,
    /// The name.
    pub name: String,
    /// The formula, when given.
    pub formula: Option<String>,
}

impl DimensionName {
    /// What it names, as [`Dimension::label`] says it: `diameter of element 1`.
    #[must_use]
    pub fn label(&self) -> String {
        format!("{} of element {}", self.kind.word(), self.element.saturating_add(1))
    }

    /// Whether `dimension` is the one it names.
    #[must_use]
    pub fn names(&self, dimension: &Dimension) -> bool {
        let at = match (self.kind, dimension) {
            (NameKind::Length, Dimension::Length(Ref::Element(i)))
            | (NameKind::Diameter, Dimension::Diameter(Ref::Element(i)))
            | (NameKind::Radius, Dimension::Radius(Ref::Element(i))) => *i,
            _ => return false,
        };
        at == self.element
    }
}

/// How a named dimension came out.
#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    /// Its value as drawn, metres.
    pub drawn: Option<f64>,
    /// Its value after the name and formula, metres.
    pub value: Option<f64>,
    /// Why its formula was refused (the name stays).
    pub formula_refused: Option<String>,
}

impl Named {
    /// Whether the formula gave another size than was drawn.
    #[must_use]
    pub fn resized(&self) -> bool {
        matches!((self.drawn, self.value), (Some(d), Some(v)) if (d - v).abs() > VALUE_TOLERANCE)
    }
}

/// One requested name: given, or why not.
#[derive(Debug, Clone, PartialEq)]
pub struct NameDone {
    /// What it names: `diameter of element 1`.
    pub label: String,
    /// The name asked for.
    pub name: String,
    /// The formula asked for.
    pub formula: Option<String>,
    /// How it came out, or why it was not named.
    pub outcome: Result<Named, String>,
}

impl SketchSpec {
    /// The sketch with names for some of its dimensions, checked: each names the length of a
    /// line, the diameter of a circle or the radius of an arc of the sketch, once, with a
    /// valid name used once and a valid formula that does not use its own name.
    ///
    /// # Errors
    ///
    /// A sentence naming the first entry that is wrong.
    pub fn with_names(mut self, names: Vec<DimensionName>) -> Result<Self, String> {
        if names.len() > MAX_ELEMENTS {
            return Err(format!("{} dimension names given; at most {MAX_ELEMENTS}.", names.len()));
        }
        for (at, n) in names.iter().enumerate() {
            let what = format!("dimension_names entry {}", at.saturating_add(1));
            let Some(element) = self.elements.get(n.element) else {
                return Err(format!(
                    "{what}: `element` {} is not an element of this sketch (1 to {}).",
                    n.element.saturating_add(1),
                    self.elements.len()
                ));
            };
            if !n.kind.suits(element) {
                return Err(format!(
                    "{what}: element {} is a {}; a {} belongs to {}.",
                    n.element.saturating_add(1),
                    element.word(),
                    n.kind.word(),
                    n.kind.element_word()
                ));
            }
            formula::check_name(&n.name, &format!("{what} name"))?;
            let name = &n.name;
            if let Some(f) = &n.formula {
                formula::check_formula(f, &format!("{what} formula"))?;
                if formula::names_used(f).iter().any(|u| formula::same(u, name)) {
                    return Err(format!("{what}: the formula of {name} uses {name} itself."));
                }
            }
            let earlier = names.iter().take(at);
            let twin = earlier.clone().find(|e| e.element == n.element && e.kind == n.kind);
            if let Some(twin) = twin {
                let label = n.label();
                return Err(format!("{what}: the {label} is named twice ({}).", twin.name));
            }
            if earlier.clone().any(|e| formula::same(&e.name, name)) {
                return Err(format!("{what}: the name {name} is given twice."));
            }
        }
        self.names = names;
        Ok(self)
    }

    /// Whether the caller named the length of line `element` (0-based): the loop's closure
    /// then leaves another line of its direction without a length when it can.
    #[must_use]
    pub fn names_length(&self, element: usize) -> bool {
        self.names.iter().any(|n| n.kind == NameKind::Length && n.element == element)
    }
}

/// Why `plan` has no dimension for `name`; `None` when it has one.
#[must_use]
pub fn unplanned(spec: &SketchSpec, plan: &ConstraintPlan, name: &DimensionName) -> Option<String> {
    if plan.dimensions.iter().any(|d| name.names(d)) {
        return None;
    }
    let number = name.element.saturating_add(1);
    if let Some((first, _)) = spec.equal.iter().find(|(_, second)| *second == name.element) {
        return Some(format!(
            "element {number} is equal to element {}, which carries the size",
            first.saturating_add(1)
        ));
    }
    let closure = format!("no length on element {number} ");
    if name.kind == NameKind::Length && plan.free.iter().any(|f| f.starts_with(&closure)) {
        return Some(
            "its length is fixed by its loop's closure (each other line of its direction is \
             named too), so it gets no dimension"
                .to_owned(),
        );
    }
    Some("the rules give it no dimension".to_owned())
}

#[cfg(test)]
mod tests;
