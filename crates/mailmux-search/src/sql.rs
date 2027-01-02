//! AST → parameterised PostgreSQL WHERE clause. User text only ever travels as bind
//! parameters; the SQL string contains nothing but fixed fragments and `$n` placeholders.

use chrono::NaiveDate;

use crate::ast::{AgeUnit, Flag, Mailbox, Node, Term};

/// A bind parameter value, in placeholder order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlParam {
    Text(String),
    Int4(i32),
    Int8(i64),
    Date(NaiveDate),
}

/// Generated filter: `sql` is a boolean expression over table alias `m` (messages),
/// safe to splice as `WHERE m.user_id = $1 AND <sql>`. `params[i]` binds to
/// placeholder `$(first_placeholder + i)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlFilter {
    pub sql: String,
    pub params: Vec<SqlParam>,
}

impl SqlFilter {
    /// Placeholder index the caller should use for its next parameter.
    pub fn next_placeholder(&self, first_placeholder: usize) -> usize {
        first_placeholder + self.params.len()
    }
}

/// Build the WHERE fragment. `first_placeholder` is the index of the first `$n` to use
/// (e.g. 2 when the caller already binds `user_id` as `$1`). Values below 1 are treated as 1.
pub fn build_where(node: &Node, first_placeholder: usize) -> SqlFilter {
    let mut b = Builder {
        first: first_placeholder.max(1),
        params: Vec::new(),
    };
    let sql = b.node(node);
    let sql = if matches!(node, Node::Or(v) if v.len() > 1) {
        format!("({sql})")
    } else {
        sql
    };
    SqlFilter {
        sql,
        params: b.params,
    }
}

struct Builder {
    first: usize,
    params: Vec<SqlParam>,
}

/// Escape LIKE metacharacters (backslash is the default ILIKE escape character).
pub fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Anywhere in the text; with `=` in front, all of it.
fn value_pattern(s: &str) -> String {
    match s.strip_prefix('=').map(str::trim) {
        Some(all) if !all.is_empty() => escape_like(all),
        _ => contains_pattern(s),
    }
}

/// In a conversation with a note for which `which` holds.
fn noted(which: &str) -> String {
    format!(
        "m.thread_id IN (SELECT nm.thread_id FROM messages nm WHERE mm_msg_key(nm.message_id_hdr, nm.blob_hash) \
         IN (SELECT unnest(tn.msg_keys) FROM thread_notes tn WHERE {which}))"
    )
}

fn contains_pattern(s: &str) -> String {
    format!("%{}%", escape_like(s))
}

impl Builder {
    fn push(&mut self, p: SqlParam) -> String {
        self.params.push(p);
        format!("${}", self.first + self.params.len() - 1)
    }

    fn text(&mut self, s: impl Into<String>) -> String {
        self.push(SqlParam::Text(s.into()))
    }

    fn node(&mut self, n: &Node) -> String {
        match n {
            Node::Term(t) => self.term(t),
            Node::Not(inner) => {
                let s = self.node(inner);
                // COALESCE so NULL columns count as "doesn't match" before negation.
                format!("NOT COALESCE({s}, FALSE)")
            }
            Node::And(v) => self.join(
                v,
                " AND ",
                "TRUE",
                |c| matches!(c, Node::Or(x) if x.len() > 1),
            ),
            Node::Or(v) => self.join(
                v,
                " OR ",
                "FALSE",
                |c| matches!(c, Node::And(x) if x.len() > 1),
            ),
        }
    }

    fn join(
        &mut self,
        v: &[Node],
        sep: &str,
        empty: &str,
        needs_paren: fn(&Node) -> bool,
    ) -> String {
        if v.is_empty() {
            return empty.to_string();
        }
        let parts: Vec<String> = v
            .iter()
            .map(|c| {
                let s = self.node(c);
                if needs_paren(c) {
                    format!("({s})")
                } else {
                    s
                }
            })
            .collect();
        parts.join(sep)
    }

    fn mailbox_exists(&mut self, value: &str) -> String {
        let p = self.text(value);
        format!(
            "EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id \
             WHERE mm.message_id = m.id AND (mb.role = {p} OR lower(mb.name) = lower({p})))"
        )
    }

    fn label(&mut self, value: &str) -> String {
        let p = self.text(value);
        format!(
            "(EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id \
             WHERE mm.message_id = m.id AND (mb.role = {p} OR lower(mb.name) = lower({p}))) \
             OR EXISTS (SELECT 1 FROM label_members lm JOIN labels l ON l.id = lm.label_id \
             WHERE lm.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash) AND lower(l.name) = lower({p})))"
        )
    }

    fn array_ilike(&mut self, column: &str, value: &str) -> String {
        let p = self.text(value_pattern(value));
        format!("EXISTS (SELECT 1 FROM unnest({column}) AS x(v) WHERE unaccent(x.v) ILIKE unaccent({p}))")
    }

    fn age(&mut self, op: &str, age: crate::ast::RelativeAge) -> String {
        // Some 4000 years at most: Postgres has no dates much before that, and
        // the whole query would fail.
        let (unit, most) = match age.unit {
            AgeUnit::Day => ("days", 1_460_000),
            AgeUnit::Week => ("weeks", 208_000),
            AgeUnit::Month => ("months", 48_000),
            AgeUnit::Year => ("years", 4_000),
        };
        let p = self.push(SqlParam::Int4(i32::try_from(age.amount).map_or(most, |n| n.min(most))));
        format!("m.date {op} now() - make_interval({unit} => {p})")
    }

    /// Or else by the parts of `word`.
    fn or_parts(&mut self, whole: String, word: &str) -> String {
        let parts = mailmux_core::words::query_parts(word);
        if parts.is_empty() {
            return whole;
        }
        let p = self.text(parts);
        format!("({whole} OR m.search_tsv @@ plainto_tsquery('simple', unaccent({p})))")
    }

    fn term(&mut self, t: &Term) -> String {
        match t {
            Term::Text(s) => {
                let p = self.text(s.as_str());
                let whole = format!("m.search_tsv @@ websearch_to_tsquery('simple', unaccent({p}))");
                self.or_parts(whole, s)
            }
            Term::Begins(s) => {
                let mut words: Vec<&str> = Vec::new();
                for w in s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
                    // Each costs the database a look at all that begins so.
                    if words.len() < 40 && !words.contains(&w) {
                        words.push(w);
                    }
                }
                let all: Vec<String> = words
                    .into_iter()
                    .map(|w| {
                        let p = self.text(w);
                        format!("m.search_tsv @@ to_tsquery('simple', quote_literal(unaccent({p})) || ':*')")
                    })
                    .collect();
                format!("({})", all.join(" AND "))
            }
            Term::Phrase(s) => {
                let p = self.text(s.as_str());
                let whole = format!("m.search_tsv @@ phraseto_tsquery('simple', unaccent({p}))");
                if s.contains(char::is_whitespace) { whole } else { self.or_parts(whole, s) }
            }
            Term::From(s) => {
                let p = self.text(value_pattern(s));
                format!("(m.from_addr ILIKE {p} OR unaccent(m.from_name) ILIKE unaccent({p}))")
            }
            Term::To(s) => self.array_ilike("m.to_addrs", s),
            Term::Cc(s) => self.array_ilike("m.cc_addrs", s),
            Term::Bcc(s) => self.array_ilike("m.bcc_addrs", s),
            Term::Filename(s) => self.array_ilike("m.attachment_names", s),
            Term::Subject(s) => {
                let p = self.text(value_pattern(s));
                format!("unaccent(m.subject) ILIKE unaccent({p})")
            }
            Term::Label(s) => self.label(s),
            Term::Account(s) => {
                let p = self.text(contains_pattern(s));
                format!("m.account_id IN (SELECT id FROM accounts WHERE email ILIKE {p} OR display_name ILIKE {p})")
            }
            Term::Group(s) => {
                let p = self.text(escape_like(s));
                format!(
                    "(m.account_id IN (SELECT unnest(account_ids) FROM account_groups WHERE name ILIKE {p}) \
                     OR EXISTS (SELECT 1 FROM group_addresses ga JOIN account_groups g ON g.id = ga.group_id \
                     WHERE g.name ILIKE {p} AND ga.account_id = m.account_id \
                     AND mm_names(ga.picked, ga.others, ga.main, m.from_addr, m.to_addrs || m.cc_addrs || m.bcc_addrs)))"
                )
            }
            Term::Category(s) => {
                let p = self.text(s.clone());
                format!("coalesce(m.category_set, mm_category(m.keywords, m.category)) = {p}")
            }
            Term::Trust(s) => {
                let p = self.text(s.clone());
                format!("coalesce(m.trust, 'normal') = {p}")
            }
            Term::HasAttachment => "m.has_attachments".to_string(),
            Term::HasNote => noted("TRUE"),
            Term::Note(s) => {
                let p = self.text(contains_pattern(s));
                noted(&format!("unaccent(tn.body) ILIKE unaccent({p})"))
            }
            Term::In(mb) => match mb {
                Mailbox::Anywhere => "TRUE".to_string(),
                other => {
                    let role = other.role().unwrap_or_default().to_string();
                    self.mailbox_exists(&role)
                }
            },
            Term::Is(flag) => match flag {
                Flag::Unread => "NOT m.is_seen".to_string(),
                Flag::Read => "m.is_seen".to_string(),
                Flag::Starred => "m.is_flagged".to_string(),
                Flag::Important => self.label("important"),
                Flag::Muted => format!(
                    "({} OR EXISTS (SELECT 1 FROM threads mt WHERE mt.id = m.thread_id AND mt.muted))",
                    self.label("muted")
                ),
                Flag::Snoozed => {
                    "EXISTS (SELECT 1 FROM threads st WHERE st.id = m.thread_id AND st.snoozed_until > now())"
                        .to_string()
                }
            },
            Term::Before(d) => {
                let p = self.push(SqlParam::Date(*d));
                format!("m.date < {p}::text::timestamptz")
            }
            Term::After(d) => {
                let p = self.push(SqlParam::Date(*d));
                format!("m.date >= {p}::text::timestamptz")
            }
            Term::OlderThan(a) => self.age("<", *a),
            Term::NewerThan(a) => self.age(">=", *a),
            Term::Larger(n) => {
                let p = self.push(SqlParam::Int8(i64::try_from(*n).unwrap_or(i64::MAX)));
                format!("m.size > {p}")
            }
            Term::Smaller(n) => {
                let p = self.push(SqlParam::Int8(i64::try_from(*n).unwrap_or(i64::MAX)));
                format!("m.size < {p}")
            }
        }
    }
}
