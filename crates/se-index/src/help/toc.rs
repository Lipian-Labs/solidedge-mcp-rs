// SPDX-License-Identifier: MIT OR Apache-2.0
//! Parsing the HTML Help table of contents (a sitemap of nested lists of objects).

use std::collections::{BTreeMap, HashMap};

use html5gum::{HtmlString, SpanBound, Spanned, Token, Tokenizer};

use super::text::decode;

/// One entry of the table of contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    /// The title shown in the contents tree (the `Name` parameter).
    pub title: String,
    /// The page the entry opens (the `Local` parameter), as written; `None` for pure headings.
    pub local: Option<String>,
    /// Nesting depth; top-level entries are 0.
    pub depth: usize,
    /// Index in [`Toc::entries`] of the enclosing entry; `None` at the top level.
    pub parent: Option<usize>,
}

/// A parsed table of contents: the entries in document order (pre-order of the tree).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Toc {
    /// Every entry with a title or a page, in document order.
    pub entries: Vec<TocEntry>,
}

impl Toc {
    /// A map from page file name to the index of the first entry that opens it, for giving topic
    /// pages their contents-tree title and place in one pass.
    #[must_use]
    pub fn index_by_local(&self) -> HashMap<&str, usize> {
        let mut map = HashMap::with_capacity(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            if let Some(local) = entry.local.as_deref() {
                map.entry(local).or_insert(index);
            }
        }
        map
    }

    /// The indices of the direct children of entry `parent`.
    #[must_use]
    pub fn children(&self, parent: usize) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.parent == Some(parent))
            .map(|(i, _)| i)
            .collect()
    }
}

/// Parse a table of contents from raw bytes (UTF-8, or UTF-16 with a BOM).
#[must_use]
pub fn parse_toc(bytes: &[u8]) -> Toc {
    parse_toc_str(&decode(bytes).0)
}

/// Parse a table of contents from text.
///
/// Every `<ul>` opens a level; each `<object type="text/sitemap">` with its `Name` and `Local`
/// parameters becomes an entry at the current level whose parent is the last entry one level up.
/// Unbalanced lists are tolerated: a stray `</ul>` at the top level is ignored, and an entry whose
/// level skips ahead gets the nearest shallower entry as parent.
#[must_use]
pub fn parse_toc_str(text: &str) -> Toc {
    let mut entries: Vec<TocEntry> = Vec::new();
    let mut level: usize = 0;
    // Index of the last entry seen at each depth (`None` for a level that was skipped).
    let mut last_at: Vec<Option<usize>> = Vec::new();
    let mut current: Option<(Option<String>, Option<String>)> = None;
    for token in Tokenizer::new(text) {
        let Ok(token) = token;
        match token {
            Token::StartTag(tag) => match tag.name.as_slice() {
                b"ul" => level = level.saturating_add(1),
                b"object" => {
                    let kind = attr(&tag.attributes, b"type").unwrap_or_default();
                    current = kind.eq_ignore_ascii_case("text/sitemap").then_some((None, None));
                }
                b"param" => {
                    if let Some((name, local)) = current.as_mut() {
                        let key = attr(&tag.attributes, b"name").unwrap_or_default();
                        let value = attr(&tag.attributes, b"value");
                        if key.eq_ignore_ascii_case("name") {
                            *name = value;
                        } else if key.eq_ignore_ascii_case("local") {
                            *local = value;
                        }
                    }
                }
                _ => {}
            },
            Token::EndTag(tag) => match tag.name.as_slice() {
                b"ul" => level = level.saturating_sub(1),
                b"object" => {
                    if let Some((name, local)) = current.take() {
                        let title = name.map(|n| n.trim().to_owned()).unwrap_or_default();
                        let local = local.map(|l| l.trim().to_owned()).filter(|l| !l.is_empty());
                        if title.is_empty() && local.is_none() {
                            continue;
                        }
                        let depth = level.saturating_sub(1);
                        last_at.truncate(depth);
                        let parent = last_at.iter().rev().flatten().next().copied();
                        let index = entries.len();
                        entries.push(TocEntry { title, local, depth, parent });
                        while last_at.len() < depth {
                            last_at.push(None);
                        }
                        last_at.push(Some(index));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    Toc { entries }
}

fn attr<S: SpanBound>(
    attributes: &BTreeMap<HtmlString, Spanned<HtmlString, S>>,
    name: &[u8],
) -> Option<String> {
    attributes
        .iter()
        .find(|(key, _)| key.as_slice() == name)
        .map(|(_, value)| String::from_utf8_lossy(&value.value).into_owned())
}
