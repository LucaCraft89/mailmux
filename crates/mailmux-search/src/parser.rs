//! Recursive-descent parser: tokens → [`Node`]. Tolerant of stray/unbalanced
//! parentheses and quotes; errors only for malformed operator values.

use chrono::NaiveDate;

use crate::ast::{AgeUnit, Flag, Mailbox, Node, RelativeAge, Term};
use crate::lexer::{tokenize, Tok};

/// Maximum group nesting depth; deeper input is rejected instead of risking stack overflow.
pub const MAX_DEPTH: usize = 64;

/// How to read dates whose year comes last (`03/04/2026`).
/// `YYYY/MM/DD` and `YYYY-MM-DD` are always read as ISO order first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateOrder {
    /// `DD/MM/YYYY` (e.g. Italian locale), falling back to `MM/DD/YYYY` if invalid.
    #[default]
    DayFirst,
    /// `MM/DD/YYYY` (US locale), falling back to `DD/MM/YYYY` if invalid.
    MonthFirst,
}

/// Parser options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ParseOptions {
    pub date_order: DateOrder,
}

/// Errors for input that cannot be interpreted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("invalid date {value:?} for {operator}: (use YYYY/MM/DD, YYYY-MM-DD or DD/MM/YYYY)")]
    InvalidDate { operator: String, value: String },
    #[error("invalid size {value:?} for {operator}: (use e.g. 500K, 10M, 1G or a byte count)")]
    InvalidSize { operator: String, value: String },
    #[error("invalid age {value:?} for {operator}: (use e.g. 3d, 2w, 6m, 1y)")]
    InvalidAge { operator: String, value: String },
    #[error("query is nested too deeply (more than {MAX_DEPTH} levels)")]
    TooDeep,
}

/// Parse with default options.
pub fn parse(input: &str) -> Result<Node, ParseError> {
    parse_with(input, ParseOptions::default())
}

/// Parse with explicit options. Never panics.
pub fn parse_with(input: &str, opts: ParseOptions) -> Result<Node, ParseError> {
    let toks = tokenize(input);
    let mut p = Parser { toks, pos: 0, opts };
    let items = p.parse_seq(0, None, None)?;
    Ok(Node::And(items).normalize())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Closer {
    Paren,
    Brace,
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    opts: ParseOptions,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn at_closer(&self, closer: Option<Closer>) -> bool {
        matches!(
            (self.peek(), closer),
            (Some(Tok::RParen), Some(Closer::Paren)) | (Some(Tok::RBrace), Some(Closer::Brace))
        )
    }

    /// Sequence of OR-expressions (implicitly ANDed) until `closer` or end of input.
    /// The closer itself is consumed if present.
    fn parse_seq(
        &mut self,
        depth: usize,
        ctx: Option<&str>,
        closer: Option<Closer>,
    ) -> Result<Vec<Node>, ParseError> {
        if depth > MAX_DEPTH {
            return Err(ParseError::TooDeep);
        }
        let mut items = Vec::new();
        loop {
            match self.peek() {
                None => break,
                _ if self.at_closer(closer) => {
                    self.bump();
                    break;
                }
                // Stray closers, dangling OR/AND: skip.
                Some(Tok::RParen | Tok::RBrace | Tok::Or | Tok::And) => {
                    self.bump();
                }
                Some(_) => {
                    if let Some(n) = self.parse_or(depth, ctx, closer)? {
                        items.push(n);
                    }
                }
            }
        }
        Ok(items)
    }

    fn parse_or(
        &mut self,
        depth: usize,
        ctx: Option<&str>,
        closer: Option<Closer>,
    ) -> Result<Option<Node>, ParseError> {
        let mut alts = Vec::new();
        if let Some(n) = self.parse_unary(depth, ctx, closer)? {
            alts.push(n);
        }
        while matches!(self.peek(), Some(Tok::Or)) {
            while matches!(self.peek(), Some(Tok::Or)) {
                self.bump();
            }
            if self.peek().is_none() || self.at_closer(closer) {
                break;
            }
            if let Some(n) = self.parse_unary(depth, ctx, closer)? {
                alts.push(n);
            }
        }
        Ok(match alts.len() {
            0 => None,
            1 => alts.pop(),
            _ => Some(Node::Or(alts)),
        })
    }

    fn parse_unary(
        &mut self,
        depth: usize,
        ctx: Option<&str>,
        closer: Option<Closer>,
    ) -> Result<Option<Node>, ParseError> {
        let mut negations = 0usize;
        while matches!(self.peek(), Some(Tok::Not)) {
            self.bump();
            negations += 1;
        }
        let node = self.parse_primary(depth, ctx, closer)?;
        Ok(node.map(|n| {
            if negations % 2 == 1 {
                Node::Not(Box::new(n))
            } else {
                n
            }
        }))
    }

    /// Parses one primary. Consumes at least one token unless at end, a closer,
    /// or OR/AND (which the callers handle).
    fn parse_primary(
        &mut self,
        depth: usize,
        ctx: Option<&str>,
        closer: Option<Closer>,
    ) -> Result<Option<Node>, ParseError> {
        if self.at_closer(closer) {
            return Ok(None);
        }
        let Some(tok) = self.peek().cloned() else {
            return Ok(None);
        };
        match tok {
            Tok::Or | Tok::And => Ok(None),
            // Stray closer belonging to nobody here: consume and ignore.
            Tok::RParen | Tok::RBrace => {
                self.bump();
                Ok(None)
            }
            Tok::Not => self.parse_unary(depth, ctx, closer),
            Tok::LParen => {
                self.bump();
                let items = self.parse_seq(depth + 1, ctx, Some(Closer::Paren))?;
                Ok(group(Node::And(items)))
            }
            Tok::LBrace => {
                self.bump();
                let items = self.parse_seq(depth + 1, ctx, Some(Closer::Brace))?;
                Ok(group(Node::Or(items)))
            }
            Tok::FieldGroup(name) => {
                self.bump();
                match self.peek() {
                    Some(Tok::LParen | Tok::LBrace) => {
                        self.parse_primary(depth, Some(&name), closer)
                    }
                    _ => Ok(None),
                }
            }
            Tok::Word(w) => {
                self.bump();
                match ctx {
                    Some(field) => self.field_term(field, &w, false),
                    None => Ok(text_term(&w, false)),
                }
            }
            Tok::Quoted(q) => {
                self.bump();
                match ctx {
                    Some(field) => self.field_term(field, &q, true),
                    None => Ok(text_term(&q, true)),
                }
            }
            Tok::Field {
                name,
                value,
                quoted,
            } => {
                self.bump();
                self.field_term(&name, &value, quoted)
            }
        }
    }

    fn field_term(
        &self,
        name: &str,
        value: &str,
        quoted: bool,
    ) -> Result<Option<Node>, ParseError> {
        let value = value.trim();
        // These look anywhere in a name or a subject already.
        let value = if quoted { value } else { value.trim_end_matches('*') };
        if value.is_empty() {
            return Ok(None);
        }
        let lower = value.to_lowercase();
        let s = || value.to_string();
        let term = match name {
            "from" => Term::From(s()),
            "to" => Term::To(s()),
            "cc" => Term::Cc(s()),
            "bcc" => Term::Bcc(s()),
            "subject" => Term::Subject(s()),
            "filename" => Term::Filename(s()),
            "label" => Term::Label(s()),
            "note" => Term::Note(s()),
            "account" => Term::Account(s()),
            "group" => Term::Group(s()),
            "category" => Term::Category(match lower.as_str() {
                "personal" => "primary".into(),
                _ => lower.clone(),
            }),
            "trust" => match lower.as_str() {
                "suspicious" | "caution" | "normal" | "trusted" => Term::Trust(lower.clone()),
                _ => return Ok(text_term(&format!("{name}:{value}"), quoted)),
            },
            "has" => match lower.as_str() {
                "attachment" | "attachments" => Term::HasAttachment,
                "note" | "notes" => Term::HasNote,
                _ => return Ok(text_term(&format!("{name}:{value}"), quoted)),
            },
            "in" => Term::In(match lower.as_str() {
                "inbox" => Mailbox::Inbox,
                "sent" => Mailbox::Sent,
                "drafts" | "draft" => Mailbox::Drafts,
                "trash" | "bin" => Mailbox::Trash,
                "spam" | "junk" => Mailbox::Spam,
                "archive" | "archived" => Mailbox::Archive,
                "anywhere" | "all" => Mailbox::Anywhere,
                _ => Mailbox::Named(s()),
            }),
            "is" => Term::Is(match lower.as_str() {
                "unread" | "unseen" => Flag::Unread,
                "read" | "seen" => Flag::Read,
                "starred" | "flagged" => Flag::Starred,
                "important" => Flag::Important,
                "muted" => Flag::Muted,
                "snoozed" => Flag::Snoozed,
                _ => return Ok(text_term(&format!("{name}:{value}"), quoted)),
            }),
            "before" | "older" => Term::Before(self.date(name, value)?),
            "after" | "newer" => Term::After(self.date(name, value)?),
            "older_than" => Term::OlderThan(parse_age(name, value)?),
            "newer_than" => Term::NewerThan(parse_age(name, value)?),
            "larger" | "size" => Term::Larger(parse_size(name, value)?),
            "smaller" => Term::Smaller(parse_size(name, value)?),
            _ => return Ok(text_term(&format!("{name}:{value}"), quoted)),
        };
        Ok(Some(Node::Term(term)))
    }

    fn date(&self, op: &str, value: &str) -> Result<NaiveDate, ParseError> {
        parse_date(value, self.opts.date_order).ok_or_else(|| ParseError::InvalidDate {
            operator: op.to_string(),
            value: value.to_string(),
        })
    }
}

fn group(n: Node) -> Option<Node> {
    if n.is_empty() || matches!(&n, Node::Or(v) if v.is_empty()) {
        None
    } else {
        Some(n)
    }
}

fn text_term(text: &str, quoted: bool) -> Option<Node> {
    let text = text.trim();
    // Pure punctuation would produce an empty tsquery: drop it.
    if !text.chars().any(char::is_alphanumeric) {
        return None;
    }
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let begins = text.strip_suffix('*').filter(|t| t.chars().filter(|c| c.is_alphanumeric()).count() > 1);
    Some(Node::Term(if quoted {
        Term::Phrase(collapsed)
    } else if let Some(start) = begins {
        Term::Begins(start.to_string())
    } else {
        Term::Text(collapsed)
    }))
}

/// Parse `YYYY/MM/DD`, `YYYY-MM-DD`, `YYYY.MM.DD` or a year-last date in the given order.
pub fn parse_date(value: &str, order: DateOrder) -> Option<NaiveDate> {
    let parts: Vec<&str> = value.split(['/', '-', '.']).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let n: Vec<u32> = parts
        .iter()
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let ymd = |y: u32, m: u32, d: u32| NaiveDate::from_ymd_opt(i32::try_from(y).ok()?, m, d);
    if parts[0].len() == 4 {
        return ymd(n[0], n[1], n[2]);
    }
    if parts[2].len() != 4 || parts[0].len() > 2 || parts[1].len() > 2 {
        return None;
    }
    let day_first = ymd(n[2], n[1], n[0]);
    let month_first = ymd(n[2], n[0], n[1]);
    match order {
        DateOrder::DayFirst => day_first.or(month_first),
        DateOrder::MonthFirst => month_first.or(day_first),
    }
}

/// Parse sizes like `10M`, `500K`, `1G`, `2MB`, `1048576`.
pub fn parse_size(op: &str, value: &str) -> Result<u64, ParseError> {
    let err = || ParseError::InvalidSize {
        operator: op.to_string(),
        value: value.to_string(),
    };
    let v = value.trim();
    let digits_end = v.find(|c: char| !c.is_ascii_digit()).unwrap_or(v.len());
    if digits_end == 0 {
        return Err(err());
    }
    let num: u64 = v[..digits_end].parse().map_err(|_| err())?;
    let suffix = v[digits_end..].to_ascii_lowercase();
    let mult: u64 = match suffix.as_str() {
        "" | "b" => 1,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        _ => return Err(err()),
    };
    num.checked_mul(mult)
        .filter(|b| i64::try_from(*b).is_ok())
        .ok_or_else(err)
}

/// Parse ages like `3d`, `2w`, `6m`, `1y`.
pub fn parse_age(op: &str, value: &str) -> Result<RelativeAge, ParseError> {
    let err = || ParseError::InvalidAge {
        operator: op.to_string(),
        value: value.to_string(),
    };
    let v = value.trim().to_ascii_lowercase();
    let unit = match v.chars().last() {
        Some('d') => AgeUnit::Day,
        Some('w') => AgeUnit::Week,
        Some('m') => AgeUnit::Month,
        Some('y') => AgeUnit::Year,
        _ => return Err(err()),
    };
    let num = &v[..v.len() - 1];
    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
        return Err(err());
    }
    let amount: u32 = num.parse().map_err(|_| err())?;
    if i32::try_from(amount).is_err() {
        return Err(err());
    }
    Ok(RelativeAge { amount, unit })
}
