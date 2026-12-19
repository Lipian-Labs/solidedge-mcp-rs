// SPDX-License-Identifier: MIT OR Apache-2.0
//! What `se_variable_set` sets on an entry besides its value: whether it is exposed as a
//! custom property, the name it is exposed under, and its comment; with the checks that need
//! no Solid Edge.
//!
//! Measured on Solid Edge 2026, the same for a variable and a named dimension: `Expose` is 0
//! or 1, and putting 1 gives the entry its own name as exposed name when it has none; putting
//! `ExposeName` also sets `Expose` to 1, and putting `Expose` back to 0 keeps the name. An
//! exposed name another exposed entry has is refused with a message box, so it is never sent:
//! the other entries' exposed names are read first, before anything is changed
//! ([`ExposeBlock`]). An empty comment clears the comment.

use super::formula::MAX_NAME_CHARS;

/// The most characters of an exposed name.
pub const MAX_EXPOSE_NAME_CHARS: usize = MAX_NAME_CHARS;
/// The most characters of a comment.
pub const MAX_COMMENT_CHARS: usize = 256;

/// The exposure and comment asked for; `None` fields are left as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    /// Expose the entry, or stop exposing it.
    pub expose: Option<bool>,
    /// The name to expose it under (trimmed); exposes it too.
    pub expose_name: Option<String>,
    /// The comment; empty clears it.
    pub comment: Option<String>,
}

impl Marks {
    /// Checked marks: an exposed name is trimmed, not empty, at most
    /// [`MAX_EXPOSE_NAME_CHARS`] characters, without control characters, and not given with
    /// `expose: false`; a comment has at most [`MAX_COMMENT_CHARS`] characters and no control
    /// characters.
    ///
    /// # Errors
    ///
    /// A sentence naming what is wrong.
    pub fn new(
        expose: Option<bool>,
        expose_name: Option<&str>,
        comment: Option<&str>,
    ) -> Result<Self, String> {
        let expose_name = expose_name.map(str::trim);
        if let Some(name) = expose_name {
            check_text(name, "expose_name", MAX_EXPOSE_NAME_CHARS)?;
            if name.is_empty() {
                return Err("`expose_name` is blank; give a name such as \"Tube OD\", or \
                            `expose: false` to stop exposing."
                    .to_owned());
            }
            if expose == Some(false) {
                return Err("`expose_name` exposes the entry, so it does not go with `expose: \
                            false`; give one of them."
                    .to_owned());
            }
        }
        if let Some(comment) = comment {
            check_text(comment, "comment", MAX_COMMENT_CHARS)?;
        }
        Ok(Self {
            expose,
            expose_name: expose_name.map(str::to_owned),
            comment: comment.map(str::to_owned),
        })
    }

    /// Whether nothing is asked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.expose.is_none() && self.expose_name.is_none() && self.comment.is_none()
    }

    /// Whether the entry is to be exposed: an exposed name is given, or `expose` is true.
    #[must_use]
    pub fn exposes(&self) -> bool {
        self.expose_name.is_some() || self.expose == Some(true)
    }

    /// Whether anything about the exposure is asked.
    #[must_use]
    pub fn asks_exposure(&self) -> bool {
        self.expose_name.is_some() || self.expose.is_some()
    }

}

/// The name `expose: true` alone exposes the entry `own` under, from the exposed name it
/// holds as read (`held`): that name when it has one, its own name when the read confirms it
/// has none. `None` when the read was not answered, so the name is not known.
#[must_use]
pub fn implicit_name(held: Option<&str>, own: &str) -> Option<String> {
    let held = held?.trim();
    Some(if held.is_empty() { own.to_owned() } else { held.to_owned() })
}

/// Whether two exposed names are the same: trimmed, ignoring case.
#[must_use]
pub fn same_exposed(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn check_text(text: &str, what: &str, most: usize) -> Result<(), String> {
    if text.chars().count() > most {
        return Err(format!("`{what}` is longer than {most} characters; shorten it."));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("`{what}` holds a control character; remove it."));
    }
    Ok(())
}

/// An entry's exposure and comment as read; `None` fields were not answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarksState {
    /// Whether it is exposed.
    pub exposed: Option<bool>,
    /// Its exposed name; kept when it is not exposed.
    pub expose_name: Option<String>,
    /// Its comment; empty when it has none.
    pub comment: Option<String>,
}

/// Why an entry cannot be exposed; found before anything is sent, so nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExposeBlock {
    /// Another exposed entry has the name.
    Taken {
        /// The exposed name the entry would get.
        name: String,
        /// The entry that has it.
        by: String,
    },
    /// The other entries' exposure or exposed names could not all be read, so a duplicate
    /// could not be ruled out.
    Unchecked {
        /// How many entries were read.
        read: usize,
        /// How many the table has, when known.
        total: Option<usize>,
    },
    /// `expose: true` came without a name and the entry's present exposed name was not
    /// answered, so the name it would be exposed under is not known.
    OwnNameUnread,
}

/// How setting the exposure and comment went, after the value or formula step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarksDone {
    /// The entry was not found again after the change; nothing was put.
    NotFound,
    /// What was asked was put.
    Put {
        /// The entry before.
        before: MarksState,
        /// The entry read back.
        after: MarksState,
        /// What Solid Edge refused, in words.
        refused: Vec<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_checked() {
        let marks = Marks::new(Some(true), Some("  Tube OD "), Some("")).unwrap();
        assert_eq!(marks.expose_name.as_deref(), Some("Tube OD"));
        assert_eq!(marks.comment.as_deref(), Some(""));
        assert!(marks.exposes() && marks.asks_exposure() && !marks.is_empty());
        let long_name = "n".repeat(MAX_EXPOSE_NAME_CHARS + 1);
        let long_comment = "c".repeat(MAX_COMMENT_CHARS + 1);
        let cases = [
            ((None, Some("   "), None), "`expose_name` is blank"),
            ((Some(false), Some("OD"), None), "does not go with `expose: false`"),
            ((None, Some(long_name.as_str()), None), "`expose_name` is longer than 64"),
            ((None, Some("a\tb"), None), "`expose_name` holds a control character"),
            ((None, None, Some(long_comment.as_str())), "`comment` is longer than 256"),
            ((None, None, Some("a\nb")), "`comment` holds a control character"),
        ];
        for ((expose, name, comment), expected) in cases {
            let err = Marks::new(expose, name, comment).unwrap_err();
            assert!(err.contains(expected), "{expected}: {err}");
        }
    }

    #[test]
    fn the_longest_texts_are_taken() {
        let name = "n".repeat(MAX_EXPOSE_NAME_CHARS);
        let comment = "c".repeat(MAX_COMMENT_CHARS);
        assert!(Marks::new(None, Some(&name), Some(&comment)).is_ok());
    }

    #[test]
    fn what_is_asked_is_told_apart() {
        let cases = [
            (Marks::default(), (true, false, false)),
            (Marks { expose: Some(true), ..Marks::default() }, (false, true, true)),
            (Marks { expose: Some(false), ..Marks::default() }, (false, false, true)),
            (Marks { expose_name: Some("OD".to_owned()), ..Marks::default() }, (false, true, true)),
            (Marks { comment: Some(String::new()), ..Marks::default() }, (false, false, false)),
        ];
        for (marks, expected) in cases {
            let got = (marks.is_empty(), marks.exposes(), marks.asks_exposure());
            assert_eq!(got, expected, "{marks:?}");
        }
    }

    #[test]
    fn the_implicit_name_is_the_held_or_the_own_and_unknown_when_not_read() {
        let cases = [
            (Some(" Old "), Some("Old")),
            (Some(""), Some("Width")),
            (Some("  "), Some("Width")),
            (None, None),
        ];
        for (held, expected) in cases {
            assert_eq!(implicit_name(held, "Width").as_deref(), expected, "{held:?}");
        }
    }

    #[test]
    fn exposed_names_compare_trimmed_ignoring_case() {
        assert!(same_exposed(" Tube OD", "tube od "));
        assert!(!same_exposed("Tube OD", "TubeOD"));
    }
}
