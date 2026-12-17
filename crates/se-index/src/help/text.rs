// SPDX-License-Identifier: MIT OR Apache-2.0
//! Turning parts of the element tree into readable text, and the small text helpers around it:
//! byte decoding, whitespace normalisation, template-directive scrubbing and link resolution.

use super::dom::{Document, Element, NodeData, NodeId};
use super::page::{CodeBlock, Language};

/// Elements that start a new line in prose.
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "br"
            | "li"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "tr"
            | "table"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "hr"
            | "section"
    )
}

fn is_cell(name: &str) -> bool {
    matches!(name, "td" | "th")
}

/// The class prefix the help template puts on per-language content (tabs and code).
const LANGUAGE_CLASS_PREFIX: &str = "i-filtered-content-";

/// The language label carried by an element's class list, e.g. `CS` or `Visual Basic`.
///
/// The label is everything after the prefix to the end of the class attribute, because the
/// template writes labels with spaces in them.
pub(crate) fn language_label(element: &Element) -> Option<&str> {
    let class = element.class();
    let start = class.find(LANGUAGE_CLASS_PREFIX)?;
    let rest = class.get(start.checked_add(LANGUAGE_CLASS_PREFIX.len())?..)?;
    let rest = rest.trim();
    (!rest.is_empty()).then_some(rest)
}

/// Decode file bytes: strip a UTF-8 BOM, decode UTF-16 with a BOM, else UTF-8 with lossy
/// replacement. The flag is `true` when something had to be replaced.
pub(crate) fn decode(bytes: &[u8]) -> (String, bool) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return utf8(rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    utf8(bytes)
}

fn utf8(bytes: &[u8]) -> (String, bool) {
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), false),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> (String, bool) {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    let mut lossy = !remainder.is_empty();
    let units = chunks.iter().map(|&pair| word(pair));
    let mut out = String::new();
    for unit in char::decode_utf16(units) {
        match unit {
            Ok(c) => out.push(c),
            Err(_) => {
                lossy = true;
                out.push(char::REPLACEMENT_CHARACTER);
            }
        }
    }
    (out, lossy)
}

/// Decode a source file that may be in any of the encodings sample code is saved in: UTF-8 (with
/// or without a BOM), UTF-16 with a BOM, or else Windows-1252 (older Visual Basic and C++
/// sources). `None` when the bytes do not look like text: a NUL byte anywhere, unless the file
/// starts with a UTF-16 byte-order mark (UTF-16 text is full of zero bytes).
pub(crate) fn decode_text(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return Some(decode(bytes).0);
    }
    if bytes.contains(&0) {
        return None;
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(decode(bytes).0);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(_) => Some(bytes.iter().map(|&b| windows_1252(b)).collect()),
    }
}

/// The characters Windows-1252 puts at 0x80..=0x9F; the five unassigned bytes map to the C1
/// control of the same value, as Windows does.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

/// One Windows-1252 byte as a character (outside 0x80..=0x9F it is Latin-1).
fn windows_1252(byte: u8) -> char {
    byte.checked_sub(0x80)
        .and_then(|i| CP1252_HIGH.get(usize::from(i)))
        .copied()
        .unwrap_or(char::from(byte))
}

/// Remove template directives such as `%%name%%` or `$$name$$` that a documentation
/// generator may leave in text: a delimiter pair around a name with no whitespace in it.
pub(crate) fn scrub_directives(text: &str) -> String {
    if !text.contains("%%") && !text.contains("$$") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let next = [rest.find("%%"), rest.find("$$")].into_iter().flatten().min();
        let Some(start) = next else {
            out.push_str(rest);
            break;
        };
        let (before, from) = rest.split_at(start);
        out.push_str(before);
        let delimiter = from.get(..2).unwrap_or("");
        let body = from.get(2..).unwrap_or("");
        let directive_len = body.find(delimiter).filter(|&end| {
            let name = body.get(..end).unwrap_or("");
            name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && !name.chars().any(char::is_whitespace)
        });
        match directive_len {
            Some(end) => {
                // Skip the whole directive: both delimiters and the name between them.
                let skip = end.saturating_add(4);
                rest = from.get(skip..).unwrap_or("");
            }
            None => {
                out.push_str(delimiter);
                rest = body;
            }
        }
    }
    out
}

/// Marks a table-cell boundary in raw prose; rendered as `|` between non-empty cells.
const CELL: &str = "\u{1f}";

/// Collapse each line's whitespace runs to single spaces, drop empty lines, scrub directives,
/// and turn cell marks into ` | ` separators (none at the start or end of a line, one at most
/// between two cells, so empty cells leave no stray bars).
pub(crate) fn normalize_prose(raw: &str) -> String {
    let scrubbed = scrub_directives(raw);
    let mut out = String::with_capacity(scrubbed.len());
    for line in scrubbed.split('\n') {
        let mut words: Vec<&str> = Vec::new();
        for word in line.split_whitespace() {
            let after_cell = words.last().is_none_or(|last| *last == CELL);
            if word == CELL && after_cell {
                continue;
            }
            words.push(word);
        }
        while words.last() == Some(&CELL) {
            words.pop();
        }
        if words.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        for (index, word) in words.into_iter().enumerate() {
            if index > 0 {
                out.push(' ');
            }
            out.push_str(if word == CELL { "|" } else { word });
        }
    }
    out
}

/// Normalise code: CRLF and CR to LF, no-break spaces to spaces, trailing whitespace per line
/// removed, blank lines at the start and end removed. Indentation and inner blank lines stay.
pub(crate) fn normalize_code(raw: &str) -> String {
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n").replace('\u{a0}', " ");
    let lines: Vec<&str> = unified.split('\n').map(str::trim_end).collect();
    let first = lines.iter().position(|l| !l.is_empty());
    let last = lines.iter().rposition(|l| !l.is_empty());
    match (first, last) {
        (Some(first), Some(last)) => lines.get(first..=last).unwrap_or(&[]).join("\n"),
        _ => String::new(),
    }
}

/// The raw text below `id`, with `br` as a line break, for code.
pub(crate) fn code_text(doc: &Document, id: NodeId) -> String {
    let mut out = String::new();
    let mut stack = vec![id];
    while let Some(next) = stack.pop() {
        match doc.node(next).map(|n| &n.data) {
            Some(NodeData::Text(text)) => out.push_str(text),
            Some(NodeData::Element(e)) => {
                if e.name == "br" {
                    out.push('\n');
                }
                stack.extend(doc.children(next).iter().rev().copied());
            }
            None => {}
        }
    }
    normalize_code(&out)
}

/// A piece of rendered content: prose or a code block.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Block {
    Text(String),
    Code(CodeBlock),
}

/// What [`render_blocks`] leaves out besides `skip`.
fn skipped_always(element: &Element) -> bool {
    element.has_class("i-section-heading-icon") || element.name == "map"
}

/// Render the content below `id` into prose and code blocks, in document order. `pre` elements
/// become code blocks whose language comes from the nearest enclosing element with a language
/// class. Elements for which `skip` returns `true` are left out with everything inside them.
pub(crate) fn render_blocks(
    doc: &Document,
    id: NodeId,
    skip: &dyn Fn(&Document, NodeId, &Element) -> bool,
) -> Vec<Block> {
    enum Step {
        Enter(NodeId),
        Leave { block: bool, language: bool },
    }
    let mut blocks = Vec::new();
    let mut prose = String::new();
    let mut languages: Vec<String> = Vec::new();
    let mut stack: Vec<Step> = doc.children(id).iter().rev().map(|&c| Step::Enter(c)).collect();
    while let Some(step) = stack.pop() {
        match step {
            Step::Leave { block, language } => {
                if block {
                    prose.push('\n');
                }
                if language {
                    languages.pop();
                }
            }
            Step::Enter(next) => match doc.node(next).map(|n| &n.data) {
                // Line ends in the source are plain whitespace in prose; `\n` marks block breaks.
                Some(NodeData::Text(text)) => {
                    prose
                        .extend(text.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }));
                }
                Some(NodeData::Element(element)) => {
                    if skipped_always(element) || skip(doc, next, element) {
                        continue;
                    }
                    if element.name == "pre" {
                        flush(&mut prose, &mut blocks);
                        let language = languages.last().map_or("", String::as_str);
                        let code = code_text(doc, next);
                        if !code.is_empty() {
                            blocks.push(Block::Code(CodeBlock {
                                language: Language::from_label(language),
                                code,
                            }));
                        }
                        continue;
                    }
                    let block = is_block(&element.name);
                    if block {
                        prose.push('\n');
                    }
                    // Every cell starts with a cell mark; marks at the start of a line (the first
                    // cell of a row) and doubled marks (empty cells) are dropped when normalising.
                    if is_cell(&element.name) {
                        prose.push(' ');
                        prose.push_str(CELL);
                        prose.push(' ');
                    }
                    let language = match language_label(element) {
                        Some(label) => {
                            languages.push(label.to_owned());
                            true
                        }
                        None => false,
                    };
                    stack.push(Step::Leave { block, language });
                    stack.extend(doc.children(next).iter().rev().map(|&c| Step::Enter(c)));
                }
                None => {}
            },
        }
    }
    flush(&mut prose, &mut blocks);
    blocks
}

fn flush(prose: &mut String, blocks: &mut Vec<Block>) {
    let text = normalize_prose(prose);
    prose.clear();
    if !text.is_empty() {
        blocks.push(Block::Text(text));
    }
}

/// Render blocks as plain text: prose lines as they are, code fenced with its language.
pub(crate) fn blocks_to_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        match block {
            Block::Text(text) => out.push_str(text),
            Block::Code(code) => {
                out.push_str("```");
                out.push_str(code.language.fence_tag());
                out.push('\n');
                out.push_str(&code.code);
                out.push_str("\n```");
            }
        }
    }
    out
}

/// Readable text below `id` (code included, fenced).
pub(crate) fn prose(doc: &Document, id: NodeId) -> String {
    blocks_to_text(&render_blocks(doc, id, &|_, _, _| false))
}

/// Readable text below `id` on one line.
pub(crate) fn inline(doc: &Document, id: NodeId) -> String {
    let mut raw = String::new();
    for node in doc.descendants(id) {
        if let Some(NodeData::Text(text)) = doc.node(node).map(|n| &n.data) {
            raw.push_str(text);
        }
        if doc.element(node).is_some_and(|e| is_block(&e.name) || is_cell(&e.name)) {
            raw.push(' ');
        }
    }
    normalize_prose(&raw.replace('\n', " "))
}

/// Resolve an `href` to the local file it names: drop the fragment and query, keep the last path
/// segment, percent-decode it. `None` for external links, pure fragments and empty targets.
pub(crate) fn resolve_href(href: &str) -> Option<String> {
    let href = href.trim();
    let lower = href.to_ascii_lowercase();
    if lower.contains("://") || lower.starts_with("mailto:") || lower.starts_with("javascript:") {
        return None;
    }
    let path = href.split(['#', '?']).next().unwrap_or("");
    let segment = path.rsplit(['/', '\\']).next().unwrap_or("");
    let decoded = percent_decode(segment);
    (!decoded.is_empty()).then_some(decoded)
}

fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&byte) = bytes.get(i) {
        if byte == b'%'
            && let Some(hex) = bytes.get(i.saturating_add(1)..i.saturating_add(3))
            && let Ok(hex) = std::str::from_utf8(hex)
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            out.push(value);
            i = i.saturating_add(3);
            continue;
        }
        out.push(byte);
        i = i.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_directives_but_keeps_lone_delimiters() {
        assert_eq!(scrub_directives("a %%fixturetext%% b"), "a  b");
        assert_eq!(scrub_directives("x$$Fixture_Heading$$y"), "xy");
        assert_eq!(scrub_directives("costs 5%% or $$ 3"), "costs 5%% or $$ 3");
        assert_eq!(scrub_directives("%%a b%%"), "%%a b%%");
    }

    #[test]
    fn decodes_boms() {
        assert_eq!(decode(b"\xEF\xBB\xBFhi"), ("hi".to_owned(), false));
        assert_eq!(decode(b"\xFF\xFEh\0i\0"), ("hi".to_owned(), false));
        assert_eq!(decode(b"\xFE\xFF\0h\0i"), ("hi".to_owned(), false));
        assert_eq!(decode(b"a\xFFb"), ("a\u{FFFD}b".to_owned(), true));
    }

    #[test]
    fn decodes_source_text() {
        assert_eq!(decode_text(b"plain").as_deref(), Some("plain"));
        assert_eq!(decode_text(b"\xEF\xBB\xBFhi").as_deref(), Some("hi"));
        assert_eq!(decode_text(b"\xFF\xFEh\0i\0").as_deref(), Some("hi"));
        assert_eq!(decode_text("caf\u{e9}".as_bytes()).as_deref(), Some("caf\u{e9}"));
        // Windows-1252: e acute, curly quotes, the euro sign and an unassigned byte.
        assert_eq!(
            decode_text(b"caf\xE9 \x93q\x94 \x80\x81").as_deref(),
            Some("caf\u{e9} \u{201C}q\u{201D} \u{20AC}\u{81}")
        );
        assert_eq!(decode_text(b"MZ\x90\0\x03"), None);
        // A NUL byte refuses UTF-8 input with or without a byte-order mark, but not UTF-16.
        assert_eq!(decode_text(b"a\0b"), None);
        assert_eq!(decode_text(b"\xEF\xBB\xBFa\0b"), None);
        assert_eq!(decode_text(b"\xFF\xFEa\0b\0").as_deref(), Some("ab"));
    }

    #[test]
    fn resolves_hrefs() {
        assert_eq!(resolve_href("Lib~Widget.html#top").as_deref(), Some("Lib~Widget.html"));
        assert_eq!(resolve_href("./sub/Read%20Me.html").as_deref(), Some("Read Me.html"));
        assert_eq!(resolve_href("https://example.invalid/x.html"), None);
        assert_eq!(resolve_href("#anchor"), None);
        assert_eq!(resolve_href("100%zz.html").as_deref(), Some("100%zz.html"));
    }

    #[test]
    fn cell_marks_become_bars_between_non_empty_cells() {
        let raw = format!(
            "  a {CELL} b \n{CELL} lead {CELL} {CELL} gap {CELL}\nonly {CELL}  \n {CELL} \n"
        );
        assert_eq!(normalize_prose(&raw), "a | b\nlead | gap\nonly");
    }

    #[test]
    fn code_normalisation() {
        assert_eq!(normalize_code("\r\n\r\n  a \r\n\r\n\u{a0}\u{a0}b\r\n  \r\n"), "  a\n\n  b");
    }
}
