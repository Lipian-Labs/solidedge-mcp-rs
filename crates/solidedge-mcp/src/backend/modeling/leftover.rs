// SPDX-License-Identifier: MIT OR Apache-2.0
//! What became of the profile set of a sketch that failed (issue 60). `se_sketch` adds a
//! profile set before it draws; when `Profile.End` refuses the profile, or a call after the
//! add fails, the set is deleted again. That clean-up is best effort: when it fails, its reason
//! is told next to the original error, never instead of it.

/// What became of the profile set an unfinished sketch added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leftover {
    /// `ProfileSet.Delete` removed it.
    Removed,
    /// It stays in the document; why it could not be removed.
    Kept(String),
}

impl Leftover {
    /// The clause an answer carries, without a full stop.
    #[must_use]
    pub fn clause(&self) -> String {
        match self {
            Self::Removed => "the unfinished sketch was removed".to_owned(),
            Self::Kept(reason) => format!("the unfinished sketch could not be removed ({reason})"),
        }
    }
}
