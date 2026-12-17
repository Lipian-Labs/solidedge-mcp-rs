// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_properties` (a document's file properties, by property set) and what
//! it shares with `se_variables`: which document a call reads ([`DocumentRef`]), what it says
//! about that document ([`DocumentHeader`], [`DocumentRead`]), capped text ([`Text`]) and
//! values ([`FieldValue`]).
//!
//! Like the rest of [`crate::backend`], nothing here borrows from COM: a second backend (the
//! phase 5 add-in) can produce the same data.

use super::DocumentKind;

/// The most characters of one string a backend keeps (a name, a value, a formula); longer
/// strings are cut on the way in and keep their full length in [`Text::chars`], so a huge
/// value never travels further than the backend.
pub const MAX_KEPT_CHARS: usize = 4096;
/// The most property sets [`Backend::properties`](super::Backend::properties) searches for a
/// set's name.
pub const MAX_SETS_SEARCHED: usize = 256;
/// The most open documents searched for a document given by name or full path.
pub const MAX_DOCUMENTS_SEARCHED: usize = 1000;

/// Which document a call reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentRef {
    /// The active document.
    Active,
    /// The open document with this full path (compared by Windows file-name rules).
    Path(String),
    /// The one open document never saved that has this name.
    Unsaved(String),
}

/// The document a call read, as far as Solid Edge said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentHeader {
    /// Its name.
    pub name: Option<String>,
    /// Its kind.
    pub kind: Option<DocumentKind>,
}

/// What a read of one document found.
#[derive(Debug, Clone, PartialEq)]
pub enum DocumentRead<T> {
    /// The document was read.
    Read {
        /// The document.
        document: DocumentHeader,
        /// What was read.
        data: T,
    },
    /// The document is of a kind the call does not read; nothing else was read.
    WrongKind {
        /// The document.
        document: DocumentHeader,
    },
    /// No document is active (only for [`DocumentRef::Active`]).
    NoActiveDocument,
}

/// A string from Solid Edge, cut to [`MAX_KEPT_CHARS`] characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Text {
    /// The text, at most [`MAX_KEPT_CHARS`] characters.
    pub text: String,
    /// How many characters the full string has.
    pub chars: usize,
}

impl Text {
    /// `text`, cut to [`MAX_KEPT_CHARS`] characters.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let chars = text.chars().count();
        let text = if chars > MAX_KEPT_CHARS {
            text.chars().take(MAX_KEPT_CHARS).collect()
        } else {
            text.to_owned()
        };
        Self { text, chars }
    }

    /// Whether the text was cut.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.chars > self.text.chars().count()
    }
}

/// A value read from Solid Edge, by the value model's types.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    /// No value (empty or null).
    Empty,
    /// Text.
    Text(Text),
    /// An integer.
    Integer(i64),
    /// A floating-point number.
    Number(f64),
    /// A boolean.
    Boolean(bool),
    /// A date as an OLE Automation date: days since 1899-12-30, the fraction the time of day.
    /// It is the stored local time, with no time zone.
    Date(f64),
    /// An exact decimal (currency or decimal), as text.
    Exact(String),
    /// An error code stored as the value.
    Error(i32),
    /// An array of this many elements (not read further).
    Array(usize),
    /// An object.
    Object,
    /// A value of a type the value model cannot convert: its `VARTYPE`.
    Unsupported(u16),
    /// Solid Edge did not answer.
    Unknown,
}

/// A window of a list: `offset..offset + limit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The first item to read, 0-based.
    pub offset: usize,
    /// The most items to read; the rest are only counted.
    pub limit: usize,
}

/// One property set of a document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertySetInfo {
    /// Its name.
    pub name: Option<Text>,
    /// How many properties it holds.
    pub count: Option<usize>,
}

/// A window of a document's property sets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertySetList {
    /// How many property sets the document has.
    pub total: usize,
    /// The 0-based position of `sets[0]`.
    pub offset: usize,
    /// The sets read.
    pub sets: Vec<PropertySetInfo>,
    /// How many of `sets` could not be read at all.
    pub unreadable: usize,
}

/// One property.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyInfo {
    /// Its name.
    pub name: Option<Text>,
    /// Its value.
    pub value: FieldValue,
}

/// A window of one property set's properties.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyList {
    /// The set's name as Solid Edge gives it.
    pub set: Option<Text>,
    /// How many properties the set holds.
    pub total: usize,
    /// The 0-based position of `items[0]`.
    pub offset: usize,
    /// The properties read; one that could not be read at all has no name and an unknown
    /// value.
    pub items: Vec<PropertyInfo>,
    /// How many of `items` could not be read at all.
    pub unreadable: usize,
}

/// What looking a property set up by name found.
#[derive(Debug, Clone, PartialEq)]
pub enum SetLookup {
    /// The set, with a window of its properties.
    Found(PropertyList),
    /// No set has that name.
    Missing {
        /// The names of the sets searched (`None`: not answered).
        names: Vec<Option<Text>>,
        /// How many sets the document has; more than `names.len()` when the search stopped at
        /// [`MAX_SETS_SEARCHED`].
        total: usize,
    },
}

/// Whether `se_properties` reads documents of `kind`: every kind but the viewers and the type
/// library's "unknown" type. A kind Solid Edge did not answer is tried.
#[must_use]
pub fn reads_properties(kind: Option<DocumentKind>) -> bool {
    !matches!(
        kind,
        Some(
            DocumentKind::Unspecified
                | DocumentKind::AssemblyViewer
                | DocumentKind::PartViewer
                | DocumentKind::DraftViewer
        )
    )
}

/// Whether two names are equal ignoring case (each character upper-cased on its own).
#[must_use]
pub fn same_name(a: &str, b: &str) -> bool {
    fn fold(c: char) -> char {
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(u), None) => u,
            _ => c,
        }
    }
    a.chars().map(fold).eq(b.chars().map(fold))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_and_keeps_its_length() {
        let short = Text::new("Supplier");
        assert_eq!(short, Text { text: "Supplier".to_owned(), chars: 8 });
        assert!(!short.is_cut());
        let long = Text::new(&"é".repeat(MAX_KEPT_CHARS + 5));
        assert_eq!(long.chars, MAX_KEPT_CHARS + 5);
        assert_eq!(long.text.chars().count(), MAX_KEPT_CHARS);
        assert!(long.is_cut());
    }

    #[test]
    fn viewers_and_the_unknown_type_have_no_properties_here() {
        assert!(reads_properties(Some(DocumentKind::Part)));
        assert!(reads_properties(Some(DocumentKind::Draft)));
        assert!(reads_properties(Some(DocumentKind::Other(42))));
        assert!(reads_properties(None));
        assert!(!reads_properties(Some(DocumentKind::PartViewer)));
        assert!(!reads_properties(Some(DocumentKind::Unspecified)));
    }

    #[test]
    fn names_compare_ignoring_case() {
        assert!(same_name("Custom", "cUSTOM"));
        assert!(same_name("Länge", "LÄNGE"));
        // Simple case mapping only: "ß" stays itself.
        assert!(!same_name("Straße", "STRASSE"));
        assert!(!same_name("Custom", "Custom "));
    }
}
