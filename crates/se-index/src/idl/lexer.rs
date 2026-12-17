// SPDX-License-Identifier: MIT OR Apache-2.0
//! Splits IDL source into tokens. Comments and whitespace are dropped; nothing here fails: an
//! unterminated string or comment ends at the end of the input with a diagnostic.

use super::model::Diagnostic;

/// What a token is. Identifier and number text is read from the source through the span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TokKind {
    /// A word: `[A-Za-z_][A-Za-z0-9_]*`.
    Ident,
    /// A run starting with a digit: `[0-9][A-Za-z0-9_.]*` (covers hex and GUID fragments).
    Number,
    /// A string literal with its escapes resolved.
    Str(String),
    /// Any other single character.
    Punct(char),
}

/// One token with its byte span in the source and its 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) kind: TokKind,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) line: u32,
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Tokenizes `source` in one pass.
pub(crate) fn tokenize(source: &str) -> (Vec<Token>, Vec<Diagnostic>) {
    let mut tokens = Vec::new();
    let mut diagnostics = Vec::new();
    let mut chars = source.char_indices().peekable();
    let mut line: u32 = 1;

    while let Some((start, c)) = chars.next() {
        let start_line = line;
        match c {
            '\n' => line = line.saturating_add(1),
            c if c.is_whitespace() => {}
            '/' if matches!(chars.peek(), Some((_, '/'))) => {
                while chars.next_if(|&(_, n)| n != '\n').is_some() {}
            }
            '/' if matches!(chars.peek(), Some((_, '*'))) => {
                chars.next();
                let mut closed = false;
                let mut prev_star = false;
                for (_, n) in chars.by_ref() {
                    if n == '\n' {
                        line = line.saturating_add(1);
                    }
                    if prev_star && n == '/' {
                        closed = true;
                        break;
                    }
                    prev_star = n == '*';
                }
                if !closed {
                    diagnostics.push(Diagnostic {
                        line: start_line,
                        message: "unterminated block comment; read to the end of the input"
                            .to_owned(),
                    });
                }
            }
            '"' => {
                let mut text = String::new();
                let mut closed = false;
                while let Some((_, n)) = chars.next() {
                    match n {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            if let Some((_, e)) = chars.next() {
                                if e == '\n' {
                                    line = line.saturating_add(1);
                                }
                                text.push(match e {
                                    'n' => '\n',
                                    't' => '\t',
                                    'r' => '\r',
                                    '0' => '\0',
                                    other => other,
                                });
                            }
                        }
                        '\n' => {
                            line = line.saturating_add(1);
                            text.push('\n');
                        }
                        // A CRLF inside a string reads as a plain line feed.
                        '\r' if matches!(chars.peek(), Some((_, '\n'))) => {}
                        other => text.push(other),
                    }
                }
                if !closed {
                    diagnostics.push(Diagnostic {
                        line: start_line,
                        message: "unterminated string literal; read to the end of the input"
                            .to_owned(),
                    });
                }
                let end = chars.peek().map_or(source.len(), |&(i, _)| i);
                tokens.push(Token { kind: TokKind::Str(text), start, end, line: start_line });
            }
            '#' => {
                diagnostics.push(Diagnostic {
                    line: start_line,
                    message: "preprocessor directive; skipped".to_owned(),
                });
                while chars.next_if(|&(_, n)| n != '\n').is_some() {}
            }
            c if is_ident_start(c) => {
                while chars.next_if(|&(_, n)| is_ident_continue(n)).is_some() {}
                let end = chars.peek().map_or(source.len(), |&(i, _)| i);
                tokens.push(Token { kind: TokKind::Ident, start, end, line: start_line });
            }
            c if c.is_ascii_digit() => {
                while chars.next_if(|&(_, n)| is_ident_continue(n) || n == '.').is_some() {}
                let end = chars.peek().map_or(source.len(), |&(i, _)| i);
                tokens.push(Token { kind: TokKind::Number, start, end, line: start_line });
            }
            other => {
                let end = chars.peek().map_or(source.len(), |&(i, _)| i);
                tokens.push(Token { kind: TokKind::Punct(other), start, end, line: start_line });
            }
        }
    }
    (tokens, diagnostics)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<TokKind> {
        tokenize(source).0.into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn drops_comments_and_counts_lines() {
        let (tokens, diags) = tokenize("// a\r\n/* b\r\n c */ x\r\n  y");
        assert!(diags.is_empty());
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].line, 3);
        assert_eq!(tokens[1].line, 4);
    }

    #[test]
    fn resolves_string_escapes_and_newlines() {
        assert_eq!(
            kinds(r#""a\"b\\c" "d""#),
            vec![TokKind::Str("a\"b\\c".to_owned()), TokKind::Str("d".to_owned())]
        );
        let (tokens, _) = tokenize("\"x\r\ny\" z");
        assert_eq!(tokens[0].kind, TokKind::Str("x\ny".to_owned()));
        assert_eq!(tokens[1].line, 2);
    }

    #[test]
    fn numbers_idents_and_punctuation() {
        assert_eq!(
            kinds("0x1F -2 _a9 ,"),
            vec![
                TokKind::Number,
                TokKind::Punct('-'),
                TokKind::Number,
                TokKind::Ident,
                TokKind::Punct(','),
            ]
        );
    }

    #[test]
    fn unterminated_constructs_give_diagnostics() {
        let (_, diags) = tokenize("x /* never closed");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 1);
        let (tokens, diags) = tokenize("\n\"never closed");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].line, 2);
        assert_eq!(tokens.len(), 1);
    }

    #[test]
    fn preprocessor_lines_are_skipped() {
        let (tokens, diags) = tokenize("#include \"x.h\"\ny");
        assert_eq!(tokens.len(), 1);
        assert_eq!(diags.len(), 1);
    }
}
