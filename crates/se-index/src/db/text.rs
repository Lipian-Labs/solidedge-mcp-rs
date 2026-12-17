// SPDX-License-Identifier: MIT OR Apache-2.0
//! Text helpers: blank detection, identifier splitting and keys, one-line summaries and the
//! full-text query builder.

/// `Some(trimmed text)` unless the text is empty or whitespace only. Many help strings in the wild
/// are a single space; they count as absent.
pub(crate) fn present(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|t| !t.is_empty())
}

/// The first of the given texts that is not blank.
pub(crate) fn first_present<'a>(texts: &[Option<&'a str>]) -> Option<&'a str> {
    texts.iter().copied().find_map(present)
}

/// The lookup key of an identifier: its letters and digits, lower-cased. `_NewEnum` and `newenum`
/// share a key, as the full-text tokenizer also drops the underscore.
pub(crate) fn key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The words inside an identifier, in order: `SpinDirection` gives `Spin`, `Direction`;
/// `IQXGizmoBars` gives `IQX`, `Gizmo`, `Bars`; `Get2DPoint` gives `Get`, `2`, `D`, `Point`.
///
/// A word starts at an upper-case letter that follows a lower-case letter or a digit, at the last
/// capital of a run of capitals followed by a lower-case letter, at a switch between letters and
/// digits, and after any character that is neither (underscores, spaces).
pub(crate) fn identifier_words(identifier: &str) -> Vec<String> {
    let chars: Vec<char> = identifier.chars().collect();
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    for (index, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            previous = None;
            continue;
        }
        let next = index.checked_add(1).and_then(|i| chars.get(i)).copied();
        let boundary = match previous {
            None => false,
            Some(p) => {
                (c.is_uppercase() && (p.is_lowercase() || p.is_numeric()))
                    || (c.is_uppercase()
                        && p.is_uppercase()
                        && next.is_some_and(char::is_lowercase))
                    || (c.is_numeric() != p.is_numeric())
            }
        };
        if boundary && !current.is_empty() {
            words.push(std::mem::take(&mut current));
        }
        current.push(c);
        previous = Some(c);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

/// The searchable split form of identifiers: their words joined by spaces, only when an
/// identifier has more than one word (a one-word name is already in the name column).
pub(crate) fn split_names<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for name in names {
        let words = identifier_words(name);
        if words.len() > 1 {
            for word in words {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&word);
            }
        }
    }
    out
}

/// The longest summary kept, in characters.
const SUMMARY_CHARS: usize = 240;

/// The first line of a text, cut at [`SUMMARY_CHARS`] characters with an ellipsis.
pub(crate) fn one_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or("").trim();
    if line.chars().count() <= SUMMARY_CHARS {
        return line.to_owned();
    }
    let mut out: String = line.chars().take(SUMMARY_CHARS).collect();
    out.push('\u{2026}');
    out
}

/// Cut `text` to at most `limit` bytes on a character boundary.
pub(crate) fn truncate_to(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or("")
}

/// The most terms a search query keeps.
pub(crate) const MAX_TERMS: usize = 16;

/// The terms of a free-text query: the runs of letters and digits, lower-cased, at most
/// [`MAX_TERMS`]. Everything else (quotes, operators, `*`, `-`, `:`, brackets) only separates.
pub(crate) fn query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for raw in query.split(|c: char| !c.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let term: String = raw.chars().flat_map(char::to_lowercase).collect();
        if !terms.contains(&term) {
            terms.push(term);
        }
        if terms.len() >= MAX_TERMS {
            break;
        }
    }
    terms
}

/// An FTS5 query from sanitised terms: each term quoted as a string (it holds only letters and
/// digits, so it cannot close the quotes) and made a prefix query, joined by `joiner` (`AND` or
/// `OR`). As every term is a quoted string, words such as `NEAR`, `AND` or `NOT` are matched as
/// words, never read as operators. Empty when there are no terms.
pub(crate) fn fts_query(terms: &[String], joiner: &str) -> String {
    terms.iter().map(|t| format!("\"{t}\"*")).collect::<Vec<_>>().join(&format!(" {joiner} "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_identifiers_into_words() {
        assert_eq!(identifier_words("SpinDirection"), ["Spin", "Direction"]);
        assert_eq!(identifier_words("IQXGizmoBars"), ["IQX", "Gizmo", "Bars"]);
        assert_eq!(identifier_words("_NewEnum"), ["New", "Enum"]);
        assert_eq!(identifier_words("Get2DPoint"), ["Get", "2", "D", "Point"]);
        assert_eq!(identifier_words("spinLeft"), ["spin", "Left"]);
        assert_eq!(identifier_words("ABC"), ["ABC"]);
        assert_eq!(identifier_words(""), Vec::<String>::new());
        assert_eq!(split_names(["Widget", "IWidgetAuto"]), "I Widget Auto");
    }

    #[test]
    fn keys_and_blanks() {
        assert_eq!(key("_NewEnum"), "newenum");
        assert_eq!(present(Some(" ")), None);
        assert_eq!(present(Some(" x ")), Some("x"));
        assert_eq!(first_present(&[Some("\t"), None, Some("b")]), Some("b"));
    }

    #[test]
    fn query_terms_drop_operators() {
        assert_eq!(query_terms("\"a\" OR b*: -c (NEAR d)"), ["a", "or", "b", "c", "near", "d"]);
        assert_eq!(fts_query(&query_terms("Spin dir"), "AND"), "\"spin\"* AND \"dir\"*");
        assert!(query_terms("*:-()\"'").is_empty());
    }

    #[test]
    fn one_line_and_truncation() {
        assert_eq!(one_line("  first\nsecond"), "first");
        assert_eq!(one_line(&"x".repeat(300)).chars().count(), SUMMARY_CHARS + 1);
        assert_eq!(truncate_to("caf\u{e9}", 4), "caf");
    }
}
