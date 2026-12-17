// SPDX-License-Identifier: MIT OR Apache-2.0
//! Links to another file inside a formula.
//!
//! Solid Edge writes a link as `@'C:\Work\Top.asm'!'1166'`: `@`, the file's full path in
//! single quotes, `!`, and the source entry's system number in hexadecimal in single quotes
//! (`1166` is 4454, system name `V4454`; seen in lower case too, `18a`). The link can be part
//! of a longer formula. Read leniently: spaces around the parts, a path or number without
//! quotes, a doubled quote inside the path read as one. A link whose path or number cannot
//! be read is kept as a link that could not be read, never dropped. Text in double quotes is
//! a string and holds no link.

/// One link in a formula.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The file's path as the formula holds it; `None` when it could not be read.
    pub path: Option<String>,
    /// The source entry's system number; `None` when it could not be read.
    pub number: Option<u32>,
    /// The link's own text in the formula.
    pub text: String,
}

impl Link {
    /// The source's system name, `V4454`, when the number was read.
    #[must_use]
    pub fn system_name(&self) -> Option<String> {
        self.number.map(|n| format!("V{n}"))
    }

    /// Whether both the path and the number were read.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.path.is_some() && self.number.is_some()
    }
}

/// A formula taken apart: its links, and the rest with each link replaced by a space (so
/// [`names_used`](crate::backend::formula::names_used) sees only the names of its own
/// document).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Split {
    /// The links, in order.
    pub links: Vec<Link>,
    /// The formula without them.
    pub rest: String,
}

/// Take `formula` apart into its links and the rest.
#[must_use]
pub fn split(formula: &str) -> Split {
    let mut links = Vec::new();
    let rest = replace_links(formula, &mut |link| {
        links.push(link);
        " ".to_owned()
    });
    Split { links, rest }
}

/// Whether `formula` holds a link (outside strings).
#[must_use]
pub fn has_link(formula: &str) -> bool {
    !split(formula).links.is_empty()
}

/// `formula` with every link replaced by what `with` makes of it.
pub fn replace_links(formula: &str, with: &mut dyn FnMut(Link) -> String) -> String {
    let mut out = String::new();
    let mut cur = Cursor { text: formula, at: 0 };
    while let Some(c) = cur.peek() {
        if c == '"' {
            let start = cur.at;
            cur.bump();
            while let Some(d) = cur.bump() {
                if d == '"' {
                    break;
                }
            }
            out.push_str(formula.get(start..cur.at).unwrap_or_default());
        } else if c == '@' {
            let start = cur.at;
            let link = read_link(&mut cur);
            let text = formula.get(start..cur.at).unwrap_or_default().to_owned();
            out.push_str(&with(Link { text, ..link }));
        } else {
            cur.bump();
            out.push(c);
        }
    }
    out
}

/// A position in a text.
struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        self.text.get(self.at..).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at = self.at.saturating_add(c.len_utf8());
        Some(c)
    }

    fn eat(&mut self, want: char) -> bool {
        if self.peek() == Some(want) {
            self.bump();
            return true;
        }
        false
    }

    fn spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }
}

/// Read one link from `@` on; the cursor ends after it (at the end of the text when its end
/// cannot be told). The text is filled in by the caller.
fn read_link(cur: &mut Cursor<'_>) -> Link {
    cur.bump();
    cur.spaces();
    let path = if cur.eat('\'') { quoted_path(cur) } else { bare_path(cur) };
    let number = match path {
        Some(_) => source_number(cur),
        None => None,
    };
    Link { path, number, text: String::new() }
}

/// A path in quotes, after the opening one: it ends at the first quote followed (after
/// spaces) by `!`, which is eaten too. `None` at the end of the text.
fn quoted_path(cur: &mut Cursor<'_>) -> Option<String> {
    let mut path = String::new();
    loop {
        match cur.bump()? {
            '\'' => {
                if cur.eat('\'') {
                    path.push('\'');
                    continue;
                }
                let save = cur.at;
                cur.spaces();
                if cur.eat('!') {
                    return Some(path);
                }
                cur.at = save;
                path.push('\'');
            }
            c => path.push(c),
        }
    }
}

/// A path without quotes: everything up to `!`, which is eaten too. `None` (at the end of
/// the text) when there is no `!`.
fn bare_path(cur: &mut Cursor<'_>) -> Option<String> {
    let mut path = String::new();
    loop {
        match cur.bump()? {
            '!' => return Some(path.trim().to_owned()).filter(|p| !p.is_empty()),
            c => path.push(c),
        }
    }
}

/// The hexadecimal system number after `!`, in quotes or not. On a bad number the cursor
/// still moves past it (to the closing quote, or past the run of letters and digits).
fn source_number(cur: &mut Cursor<'_>) -> Option<u32> {
    cur.spaces();
    let quoted = cur.eat('\'');
    let mut digits = String::new();
    while let Some(c) = cur.peek() {
        if quoted && c == '\'' {
            break;
        }
        if !quoted && !c.is_alphanumeric() {
            break;
        }
        digits.push(c);
        cur.bump();
    }
    let closed = !quoted || cur.eat('\'');
    let digits = digits.trim();
    let well_formed = closed
        && (1..=8).contains(&digits.len())
        && digits.chars().all(|c| c.is_ascii_hexdigit());
    if !well_formed {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::formula::names_used;

    fn one(formula: &str) -> Link {
        let s = split(formula);
        assert_eq!(s.links.len(), 1, "{formula}: {s:?}");
        s.links[0].clone()
    }

    #[test]
    fn hex_numbers_decode_to_system_names() {
        let link = one("@'C:\\Work\\Top.asm'!'1166'");
        assert_eq!(link.path.as_deref(), Some("C:\\Work\\Top.asm"));
        assert_eq!(link.number, Some(4454));
        assert_eq!(link.system_name().as_deref(), Some("V4454"));
        assert_eq!(link.text, "@'C:\\Work\\Top.asm'!'1166'");
        assert_eq!(one("@'C:\\W\\lk-asm.asm'!'18a'").system_name().as_deref(), Some("V394"));
    }

    #[test]
    fn links_inside_longer_formulas_leave_the_names_around_them() {
        let s = split("2*@'C:\\A B\\Top.asm'!'1A' + Width/2");
        assert_eq!(s.links.len(), 1);
        assert_eq!(s.links[0].number, Some(26));
        assert_eq!(names_used(&s.rest), ["Width"]);
        let s = split("IF(@'C:\\T.asm'!'10' > 1, @'C:\\U.par'!'11', Depth)");
        assert_eq!(s.links.len(), 2);
        assert_eq!(s.links[1].path.as_deref(), Some("C:\\U.par"));
        assert_eq!(names_used(&s.rest), ["Depth"]);
    }

    #[test]
    fn quotes_inside_the_path_and_spaces_are_read() {
        assert_eq!(one("@'C:\\it's\\A.par'!'F'").path.as_deref(), Some("C:\\it's\\A.par"));
        assert_eq!(one("@'C:\\it''s\\A.par'!'F'").path.as_deref(), Some("C:\\it's\\A.par"));
        let link = one("@ 'C:\\A.par' ! 'ff' ");
        assert_eq!((link.path.as_deref(), link.number), (Some("C:\\A.par"), Some(255)));
        let link = one("@C:\\A.par!1F");
        assert_eq!((link.path.as_deref(), link.number), (Some("C:\\A.par"), Some(31)));
    }

    #[test]
    fn bad_or_missing_parts_are_unknown_links() {
        let link = one("@'C:\\A.par'!'XYZ' + Width");
        assert_eq!((link.path.as_deref(), link.number), (Some("C:\\A.par"), None));
        assert!(!link.is_known());
        assert_eq!(names_used(&split("@'C:\\A.par'!'XYZ' + Width").rest), ["Width"]);
        assert_eq!(one("@'C:\\A.par'").path, None);
        assert_eq!(one("@'C:\\A.par'!'12").number, None);
        assert_eq!(one("@'C:\\A.par'!'123456789'").number, None);
        assert_eq!(one("@").path, None);
    }

    #[test]
    fn strings_hold_no_links() {
        let s = split("\"@'C:\\A.par'!'1'\" & Width");
        assert!(s.links.is_empty());
        assert!(!has_link("\"@x\""));
        assert!(has_link("1 + @'C:\\A.par'!'1'"));
    }

    #[test]
    fn links_can_be_rewritten() {
        let text = replace_links("2*@'C:\\W\\Top.asm'!'1166'", &mut |l| {
            format!("<{}>", l.system_name().unwrap_or_default())
        });
        assert_eq!(text, "2*<V4454>");
    }
}
