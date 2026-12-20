//! Tokenizer for the query language. Never fails.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Tok {
    LParen,
    RParen,
    LBrace,
    RBrace,
    Or,
    And,
    Not,
    Word(String),
    /// Quoted text (closing quote may be missing; text runs to end of input).
    Quoted(String),
    /// `name:value` for a known operator; `quoted` tells whether the value was quoted.
    Field {
        name: String,
        value: String,
        quoted: bool,
    },
    /// `name:(` or `name:{` — operator applied to the following group.
    FieldGroup(String),
}

pub(crate) const KNOWN_FIELDS: &[&str] = &[
    "from",
    "to",
    "cc",
    "bcc",
    "subject",
    "has",
    "filename",
    "label",
    "in",
    "is",
    "before",
    "after",
    "older",
    "newer",
    "older_than",
    "newer_than",
    "larger",
    "smaller",
    "size",
    "account",
    "group",
    "category",
    "trust",
];

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\u{201C}' | '\u{201D}' | '\u{201E}')
}

fn is_word_break(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}' | '|') || is_quote(c)
}

pub(crate) fn tokenize(input: &str) -> Vec<Tok> {
    let chars: Vec<char> = input.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            '{' => {
                toks.push(Tok::LBrace);
                i += 1;
            }
            '}' => {
                toks.push(Tok::RBrace);
                i += 1;
            }
            '|' => {
                toks.push(Tok::Or);
                i += 1;
            }
            '-' => {
                // Negation only when directly attached to something.
                if chars.get(i + 1).is_some_and(|n| !n.is_whitespace()) {
                    toks.push(Tok::Not);
                }
                i += 1;
            }
            c if is_quote(c) => {
                let (text, next) = read_quoted(&chars, i + 1);
                toks.push(Tok::Quoted(text));
                i = next;
            }
            _ => {
                let start = i;
                while i < chars.len() && !is_word_break(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                match word.as_str() {
                    "OR" => {
                        toks.push(Tok::Or);
                        continue;
                    }
                    "AND" => {
                        toks.push(Tok::And);
                        continue;
                    }
                    "NOT" => {
                        toks.push(Tok::Not);
                        continue;
                    }
                    _ => {}
                }
                if let Some(colon) = word.find(':') {
                    let name = word[..colon].to_ascii_lowercase();
                    if KNOWN_FIELDS.contains(&name.as_str()) {
                        let rest = &word[colon + 1..];
                        if !rest.is_empty() {
                            toks.push(Tok::Field {
                                name,
                                value: rest.to_string(),
                                quoted: false,
                            });
                            continue;
                        }
                        // Value is attached immediately after the colon.
                        match chars.get(i) {
                            Some(q) if is_quote(*q) => {
                                let (text, next) = read_quoted(&chars, i + 1);
                                i = next;
                                toks.push(Tok::Field {
                                    name,
                                    value: text,
                                    quoted: true,
                                });
                            }
                            Some('(') | Some('{') => toks.push(Tok::FieldGroup(name)),
                            // `from:` with nothing attached: operator without value, dropped.
                            _ => {}
                        }
                        continue;
                    }
                }
                toks.push(Tok::Word(word));
            }
        }
    }
    toks
}

/// Read until a closing quote (or end of input). Returns text and index after the quote.
fn read_quoted(chars: &[char], mut i: usize) -> (String, usize) {
    let start = i;
    while i < chars.len() && !is_quote(chars[i]) {
        i += 1;
    }
    let text: String = chars[start..i].iter().collect();
    let next = if i < chars.len() { i + 1 } else { i };
    (text.trim().to_string(), next)
}
