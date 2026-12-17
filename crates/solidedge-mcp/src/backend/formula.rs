// SPDX-License-Identifier: MIT OR Apache-2.0
//! Variable names and formulas without Solid Edge: the checks a name and a formula must pass,
//! the names a formula uses, the loop a new formula would close, and Solid Edge's refusal codes
//! in words.
//!
//! # Names in a formula
//!
//! A name is a whole identifier: a letter or underscore, then letters, digits and underscores.
//! A word glued to a number (`2in`, `1e3`) belongs to the number; a word followed by `(` is a
//! function (`IF`, `INT`, `SIN`); text in double quotes is a string. Names compare ignoring
//! case. A unit word after a space (`2 in`) is read as a name, which matters only when the
//! table has a variable of that name.
//!
//! # Loops
//!
//! Every entry of the variable table (variables and dimensions) uses the names in its formula.
//! Giving `name` a new formula closes a loop when one of the names the formula uses leads back
//! to `name`. [`find_loop`] searches breadth first, so the loop it reports is a shortest one.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};

/// The longest variable name taken, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// The longest formula taken, in characters.
pub const MAX_FORMULA_CHARS: usize = 256;

/// `scode` Solid Edge raises when a formula uses its own variable (measured on Solid Edge 2026).
pub const SCODE_USES_ITSELF: i32 = 0x8001_0019_u32 as i32;
/// `scode` for a formula that would close a longer loop, also through a dimension.
pub const SCODE_LOOP: i32 = 0x8001_0007_u32 as i32;
/// `scode` for a formula that names something the table does not have.
pub const SCODE_UNKNOWN_NAME: i32 = 0x8001_0006_u32 as i32;
/// `scode` for a name that exists already.
pub const SCODE_NAME_EXISTS: i32 = 0x8001_0005_u32 as i32;

/// Why Solid Edge refused a name or a formula; it keeps the old formula then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaRefusal {
    /// The formula uses its own variable.
    UsesItself,
    /// The formula would close a longer loop.
    Loop,
    /// The formula names something the table does not have.
    UnknownName,
    /// The name exists already.
    NameExists,
}

impl FormulaRefusal {
    /// The refusal behind one of the four `scode`s, `None` for any other.
    #[must_use]
    pub fn from_scode(scode: i32) -> Option<Self> {
        match scode {
            SCODE_USES_ITSELF => Some(Self::UsesItself),
            SCODE_LOOP => Some(Self::Loop),
            SCODE_UNKNOWN_NAME => Some(Self::UnknownName),
            SCODE_NAME_EXISTS => Some(Self::NameExists),
            _ => None,
        }
    }

    /// The `scode`.
    #[must_use]
    pub fn scode(self) -> i32 {
        match self {
            Self::UsesItself => SCODE_USES_ITSELF,
            Self::Loop => SCODE_LOOP,
            Self::UnknownName => SCODE_UNKNOWN_NAME,
            Self::NameExists => SCODE_NAME_EXISTS,
        }
    }

    /// What it means, for `name`.
    #[must_use]
    pub fn words(self, name: &str) -> String {
        let code = self.scode();
        match self {
            Self::UsesItself => format!("the formula of {name} uses {name} itself ({code:#010X})"),
            Self::Loop => format!(
                "the formula of {name} would close a loop of variables or dimensions that use \
                 one another ({code:#010X})"
            ),
            Self::UnknownName => format!(
                "the formula of {name} names a variable or dimension the document does not have \
                 ({code:#010X})"
            ),
            Self::NameExists => format!(
                "the name {name} is already used by another variable or dimension ({code:#010X})"
            ),
        }
    }
}

/// Check a variable name: a letter, then letters, digits and underscores, at most
/// [`MAX_NAME_CHARS`].
///
/// # Errors
///
/// A sentence naming what is wrong.
pub fn check_name(name: &str, what: &str) -> Result<(), String> {
    let count = name.chars().count();
    let mut chars = name.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if count == 0 || count > MAX_NAME_CHARS || !first_ok || !rest_ok {
        return Err(format!(
            "`{what}` must start with a letter and hold only letters, digits and underscores, \
             at most {MAX_NAME_CHARS} characters, like Width or Tube_OD."
        ));
    }
    Ok(())
}

/// Check a formula: not blank, at most [`MAX_FORMULA_CHARS`], and no link to another file
/// (one that starts with `@` or holds `!`).
///
/// # Errors
///
/// A sentence naming what is wrong.
pub fn check_formula(formula: &str, what: &str) -> Result<(), String> {
    let trimmed = formula.trim();
    if trimmed.is_empty() {
        return Err(format!("`{what}` is blank; give a formula such as Width/2 or 2 in."));
    }
    if formula.chars().count() > MAX_FORMULA_CHARS {
        return Err(format!("`{what}` is longer than {MAX_FORMULA_CHARS} characters; shorten it."));
    }
    if trimmed.starts_with('@') || trimmed.contains('!') {
        return Err(format!(
            "`{what}` links to another file; links between files are not supported yet. Use \
             names of this document only."
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!("`{what}` holds a control character; remove it."));
    }
    Ok(())
}

fn word_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The names `formula` uses, each once (the first spelling), in order of first use; see the
/// module notes for what counts.
#[must_use]
pub fn names_used(formula: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut it = formula.char_indices().peekable();
    while let Some((at, c)) = it.next() {
        if c == '"' {
            // A string: everything up to the closing quote.
            for (_, d) in it.by_ref() {
                if d == '"' {
                    break;
                }
            }
        } else if c.is_ascii_digit() || c == '.' {
            // A number with whatever is glued to it (an exponent, a unit).
            while it.next_if(|&(_, d)| word_char(d) || d == '.').is_some() {}
        } else if word_start(c) {
            while it.next_if(|&(_, d)| word_char(d)).is_some() {}
            let end = it.peek().map_or(formula.len(), |&(p, _)| p);
            let word = formula.get(at..end).unwrap_or_default();
            let rest = formula.get(end..).unwrap_or_default();
            let is_function = rest.trim_start().starts_with('(');
            if !is_function && !word.is_empty() && !out.iter().any(|w| same(w, word)) {
                out.push(word.to_owned());
            }
        }
    }
    out
}

/// Whether two names are one name (ignoring case).
#[must_use]
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// One entry of the variable table as the loop check sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableEntry {
    /// Its name as the table shows it.
    pub name: String,
    /// Its formula, empty when it has none.
    pub formula: String,
}

/// The loop giving `name` the formula `formula` would close, as the names along it from
/// `name` back to `name` (`["Width", "TubeOD", "Width"]`); `None` when there is none. The
/// entry of `name` in `table`, if any, is replaced by the new formula.
#[must_use]
pub fn find_loop(name: &str, formula: &str, table: &[TableEntry]) -> Option<Vec<String>> {
    let goal = name.to_lowercase();
    let graph: HashMap<String, (&str, Vec<String>)> = table
        .iter()
        .map(|e| {
            let uses = names_used(&e.formula).iter().map(|u| u.to_lowercase()).collect();
            (e.name.to_lowercase(), (e.name.as_str(), uses))
        })
        .collect();
    let shown = |k: &str| graph.get(k).map_or_else(|| k.to_owned(), |(n, _)| (*n).to_owned());
    // Each name reached, with the name that reached it.
    let mut parent: HashMap<String, String> = HashMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for used in names_used(formula) {
        let k = used.to_lowercase();
        if k == goal {
            return Some(vec![name.to_owned(), name.to_owned()]);
        }
        if let Entry::Vacant(slot) = parent.entry(k.clone()) {
            slot.insert(goal.clone());
            queue.push_back(k);
        }
    }
    while let Some(node) = queue.pop_front() {
        let Some((_, uses)) = graph.get(&node) else { continue };
        for used in uses {
            if *used == goal {
                let mut path = vec![name.to_owned()];
                path.extend(chain(&parent, &node, &goal).iter().map(|k| shown(k.as_str())));
                path.push(name.to_owned());
                return Some(path);
            }
            if let Entry::Vacant(slot) = parent.entry(used.clone()) {
                slot.insert(node.clone());
                queue.push_back(used.clone());
            }
        }
    }
    None
}

/// The names from the first one reached after `goal` down to `last`.
fn chain(parent: &HashMap<String, String>, last: &str, goal: &str) -> Vec<String> {
    let mut out = vec![last.to_owned()];
    let mut at = last.to_owned();
    // Every step moves one name up the tree of first reaches, so this ends; the bound is a guard.
    for _ in 0..parent.len() {
        match parent.get(&at) {
            Some(up) if up != goal => {
                out.push(up.clone());
                at.clone_from(up);
            }
            _ => break,
        }
    }
    out.reverse();
    out
}

/// The entries of `table` whose formulas use `name` directly, in table order.
#[must_use]
pub fn dependents(name: &str, table: &[TableEntry]) -> Vec<String> {
    table
        .iter()
        .filter(|e| !same(&e.name, name))
        .filter(|e| names_used(&e.formula).iter().any(|u| same(u, name)))
        .map(|e| e.name.clone())
        .collect()
}

/// A loop in words: `Width -> TubeOD -> Width`.
#[must_use]
pub fn loop_text(path: &[String]) -> String {
    path.join(" -> ")
}

#[cfg(test)]
mod tests;
