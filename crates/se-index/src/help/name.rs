// SPDX-License-Identifier: MIT OR Apache-2.0
//! Classifying a help file name into the kind of page it is.

/// What kind of page a file name denotes. See [`PageName`] for the naming rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageKind {
    /// A type-library page: `<Lib>_P.html` (overview) or `<Lib>_references.html`.
    Library,
    /// A type overview: `<Lib>~<Type>.html`.
    Type,
    /// The member list of a type: `<Lib>~<Type>_members.html`.
    Members,
    /// One member of a type: `<Lib>~<Type>~<Member>.html`.
    Member,
    /// Anything else: programmer's-guide topics, what's-new pages and names that do not follow
    /// the API naming scheme.
    Topic,
}

/// A help file name split into its parts.
///
/// API pages are named after the library, type and member they document, joined by `~`. The
/// library is whatever precedes the first `~`; no list of libraries is built in. Event pages carry
/// an `_EV` suffix on the member name, which is removed here. Names with more than three
/// `~`-separated parts or an empty part are [`PageName::Topic`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PageName {
    /// A type-library page (`<Lib>_P` or `<Lib>_references`).
    Library {
        /// The library, e.g. `FixtureLib`.
        library: String,
    },
    /// A type overview page (`<Lib>~<Type>`).
    Type {
        /// The library the type belongs to.
        library: String,
        /// The type (object, collection, enumeration or structure).
        type_name: String,
    },
    /// The member list of a type (`<Lib>~<Type>_members`).
    Members {
        /// The library the type belongs to.
        library: String,
        /// The type whose members are listed.
        type_name: String,
    },
    /// One member (`<Lib>~<Type>~<Member>`, events with `_EV` removed).
    Member {
        /// The library the type belongs to.
        library: String,
        /// The type the member belongs to.
        type_name: String,
        /// The member (property, method or event).
        member: String,
    },
    /// Any other page; `stem` is the file name without its extension.
    Topic {
        /// The file name without the `.html` / `.htm` extension.
        stem: String,
    },
}

impl PageName {
    /// The kind of page.
    #[must_use]
    pub fn kind(&self) -> PageKind {
        match self {
            Self::Library { .. } => PageKind::Library,
            Self::Type { .. } => PageKind::Type,
            Self::Members { .. } => PageKind::Members,
            Self::Member { .. } => PageKind::Member,
            Self::Topic { .. } => PageKind::Topic,
        }
    }

    /// The library, for API pages.
    #[must_use]
    pub fn library(&self) -> Option<&str> {
        match self {
            Self::Library { library }
            | Self::Type { library, .. }
            | Self::Members { library, .. }
            | Self::Member { library, .. } => Some(library),
            Self::Topic { .. } => None,
        }
    }

    /// The type, for type, member-list and member pages.
    #[must_use]
    pub fn type_name(&self) -> Option<&str> {
        match self {
            Self::Type { type_name, .. }
            | Self::Members { type_name, .. }
            | Self::Member { type_name, .. } => Some(type_name),
            Self::Library { .. } | Self::Topic { .. } => None,
        }
    }

    /// The member, for member pages.
    #[must_use]
    pub fn member(&self) -> Option<&str> {
        match self {
            Self::Member { member, .. } => Some(member),
            _ => None,
        }
    }
}

/// Strip a case-insensitive `.html` or `.htm` extension.
fn html_stem(file_name: &str) -> Option<&str> {
    for ext in [".html", ".htm"] {
        let split = file_name.len().checked_sub(ext.len());
        if let Some(split) = split
            && let (Some(stem), Some(tail)) = (file_name.get(..split), file_name.get(split..))
            && tail.eq_ignore_ascii_case(ext)
        {
            return Some(stem);
        }
    }
    None
}

/// Classify a help file name (a bare name or a path; only the last component counts).
///
/// Returns `None` when the name has no `.html` / `.htm` extension or nothing before it. Pure: it
/// looks at the name only, never at the file.
#[must_use]
pub fn classify_file_name(file_name: &str) -> Option<PageName> {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let stem = html_stem(base)?;
    if stem.is_empty() {
        return None;
    }
    let topic = || PageName::Topic { stem: stem.to_owned() };
    if stem.contains('~') {
        let parts: Vec<&str> = stem.split('~').collect();
        if parts.iter().any(|p| p.is_empty()) {
            return Some(topic());
        }
        return Some(match parts.as_slice() {
            [library, type_part] => match type_part.strip_suffix("_members") {
                Some(type_name) if !type_name.is_empty() => PageName::Members {
                    library: (*library).to_owned(),
                    type_name: type_name.to_owned(),
                },
                _ => PageName::Type {
                    library: (*library).to_owned(),
                    type_name: (*type_part).to_owned(),
                },
            },
            [library, type_name, member_part] => {
                let member = member_part
                    .strip_suffix("_EV")
                    .filter(|m| !m.is_empty())
                    .unwrap_or(member_part);
                PageName::Member {
                    library: (*library).to_owned(),
                    type_name: (*type_name).to_owned(),
                    member: member.to_owned(),
                }
            }
            _ => topic(),
        });
    }
    for suffix in ["_P", "_references"] {
        if let Some(library) = stem.strip_suffix(suffix)
            && !library.is_empty()
        {
            return Some(PageName::Library { library: library.to_owned() });
        }
    }
    Some(topic())
}
