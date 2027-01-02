use chrono::NaiveDate;

use crate::*;

fn t(term: Term) -> Node {
    Node::Term(term)
}
fn not(n: Node) -> Node {
    Node::Not(Box::new(n))
}
fn text(s: &str) -> Node {
    t(Term::Text(s.into()))
}
fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}
fn p(s: &str) -> Node {
    parse(s).unwrap_or_else(|e| panic!("parse {s:?} failed: {e}"))
}

// ---------------------------------------------------------------- parser

#[test]
fn empty_and_whitespace() {
    assert!(p("").is_empty());
    assert!(p("   \t\n ").is_empty());
}

#[test]
fn bare_words_are_anded() {
    assert_eq!(
        p("hello world"),
        Node::And(vec![text("hello"), text("world")])
    );
    assert_eq!(p("hello"), text("hello"));
}

#[test]
fn the_big_example() {
    let q = p(
        r#"from:"Mario Rossi" -label:work (subject:fattura OR subject:invoice) larger:5M after:2026/01/01"#,
    );
    assert_eq!(
        q,
        Node::And(vec![
            t(Term::From("Mario Rossi".into())),
            not(t(Term::Label("work".into()))),
            Node::Or(vec![
                t(Term::Subject("fattura".into())),
                t(Term::Subject("invoice".into()))
            ]),
            t(Term::Larger(5 * 1024 * 1024)),
            t(Term::After(date(2026, 1, 1))),
        ])
    );
}

#[test]
fn or_variants_and_precedence() {
    let expected = Node::Or(vec![text("a"), text("b")]);
    assert_eq!(p("a OR b"), expected);
    assert_eq!(p("a | b"), expected);
    assert_eq!(p("a|b"), expected);
    assert_eq!(p("{a b}"), expected);
    // lowercase "or" is a plain word, as in Gmail
    assert_eq!(
        p("a or b"),
        Node::And(vec![text("a"), text("or"), text("b")])
    );
    // OR binds tighter than implicit AND
    assert_eq!(
        p("x a OR b"),
        Node::And(vec![text("x"), Node::Or(vec![text("a"), text("b")])])
    );
    assert_eq!(
        p("a OR b OR c"),
        Node::Or(vec![text("a"), text("b"), text("c")])
    );
    // explicit AND is a no-op
    assert_eq!(p("a AND b"), Node::And(vec![text("a"), text("b")]));
}

#[test]
fn negation_forms() {
    assert_eq!(p("-spam"), not(text("spam")));
    assert_eq!(p("NOT spam"), not(text("spam")));
    assert_eq!(p("--spam"), text("spam"));
    assert_eq!(p("NOT -spam"), text("spam"));
    assert_eq!(p("-(a b)"), not(Node::And(vec![text("a"), text("b")])));
    assert_eq!(p(r#"-"buy now""#), not(t(Term::Phrase("buy now".into()))));
    // hyphen inside a word is not negation; lone dash is ignored
    assert_eq!(p("e-mail"), text("e-mail"));
    assert_eq!(p("a - b"), Node::And(vec![text("a"), text("b")]));
}

#[test]
fn nested_negation() {
    assert_eq!(
        p("-(a -(b OR -c))"),
        not(Node::And(vec![
            text("a"),
            not(Node::Or(vec![text("b"), not(text("c"))]))
        ]))
    );
    assert_eq!(
        p("-{from:a from:b}"),
        not(Node::Or(vec![
            t(Term::From("a".into())),
            t(Term::From("b".into()))
        ]))
    );
}

#[test]
fn unbalanced_parens_are_tolerated() {
    assert_eq!(p("(a b"), Node::And(vec![text("a"), text("b")]));
    assert_eq!(p("a b)"), Node::And(vec![text("a"), text("b")]));
    assert_eq!(p(")))a((("), text("a"));
    assert_eq!(p("()"), Node::empty());
    assert_eq!(p("{}"), Node::empty());
    assert_eq!(p("(a OR b"), Node::Or(vec![text("a"), text("b")]));
    assert_eq!(p("{a b)"), Node::Or(vec![text("a"), text("b")]));
}

#[test]
fn dangling_operators() {
    assert_eq!(p("OR"), Node::empty());
    assert_eq!(p("a OR"), text("a"));
    assert_eq!(p("OR a"), text("a"));
    assert_eq!(p("a OR OR b"), Node::Or(vec![text("a"), text("b")]));
    assert_eq!(p("NOT"), Node::empty());
    assert_eq!(p("-"), Node::empty());
    assert_eq!(p("| | AND"), Node::empty());
}

#[test]
fn only_operators() {
    assert!(p("from: to: subject:").is_empty());
    assert_eq!(p("is:unread"), t(Term::Is(Flag::Unread)));
    assert_eq!(
        p("is:unread has:attachment in:inbox"),
        Node::And(vec![
            t(Term::Is(Flag::Unread)),
            t(Term::HasAttachment),
            t(Term::In(Mailbox::Inbox))
        ])
    );
}

#[test]
fn quotes() {
    assert_eq!(p(r#""hello world""#), t(Term::Phrase("hello world".into())));
    // stray / unterminated quote runs to end of input
    assert_eq!(
        p(r#"foo "bar baz"#),
        Node::And(vec![text("foo"), t(Term::Phrase("bar baz".into()))])
    );
    assert_eq!(p(r#"from:"Mario"#), t(Term::From("Mario".into())));
    assert_eq!(p(r#"""#), Node::empty());
    assert_eq!(p(r#""" a"#), text("a"));
    assert_eq!(p("“curly quotes”"), t(Term::Phrase("curly quotes".into())));
    assert_eq!(
        p(r#"subject:"  spaced   out ""#),
        t(Term::Subject("spaced   out".into()))
    );
    assert_eq!(p(r#""a   b""#), t(Term::Phrase("a b".into())));
}

#[test]
fn unicode_and_accents() {
    assert_eq!(
        p("perché città"),
        Node::And(vec![text("perché"), text("città")])
    );
    assert_eq!(
        p("from:jos\u{e9}@exämple.it"),
        t(Term::From("josé@exämple.it".into()))
    );
    assert_eq!(p("東京 -😀"), Node::And(vec![text("東京")]).normalize());
    assert_eq!(
        p("label:Lavoro/Clienti"),
        t(Term::Label("Lavoro/Clienti".into()))
    );
    // multi-byte characters around operators must not break slicing
    assert_eq!(p("ü:ü é:"), Node::And(vec![text("ü:ü"), text("é:")]));
}

#[test]
fn punctuation_only_words_are_dropped() {
    assert_eq!(p("!!! ... a"), text("a"));
    assert_eq!(p(r#""!!!""#), Node::empty());
}

#[test]
fn unknown_operator_is_plain_term() {
    assert_eq!(p("foo:bar"), text("foo:bar"));
    assert_eq!(p("https://example.com"), text("https://example.com"));
    assert_eq!(p("is:nonsense"), text("is:nonsense"));
    assert_eq!(p("has:drive"), text("has:drive"));
}

#[test]
fn operators_case_insensitive() {
    assert_eq!(p("FROM:Mario"), t(Term::From("Mario".into())));
    assert_eq!(p("Is:Starred"), t(Term::Is(Flag::Starred)));
    assert_eq!(p("in:INBOX"), t(Term::In(Mailbox::Inbox)));
}

#[test]
fn all_simple_operators() {
    assert_eq!(p("to:a@b.c"), t(Term::To("a@b.c".into())));
    assert_eq!(p("cc:x"), t(Term::Cc("x".into())));
    assert_eq!(p("bcc:x"), t(Term::Bcc("x".into())));
    assert_eq!(p("filename:pdf"), t(Term::Filename("pdf".into())));
    assert_eq!(p("account:work@x.it"), t(Term::Account("work@x.it".into())));
    assert_eq!(p("group:Work"), t(Term::Group("Work".into())));
    assert_eq!(p("category:Promotions"), t(Term::Category("promotions".into())));
    assert_eq!(p("category:personal"), t(Term::Category("primary".into())));
    assert_eq!(p("trust:Suspicious"), t(Term::Trust("suspicious".into())));
    assert_eq!(p("trust:maybe"), t(Term::Text("trust:maybe".into())));
    assert_eq!(p("has:attachments"), t(Term::HasAttachment));
    assert_eq!(p("has:note"), t(Term::HasNote));
    assert!(crate::asks_notes(&p("bill (from:a OR -note:b)")) && !crate::asks_notes(&p("note")));
    assert_eq!(p("note:\"call back\""), t(Term::Note("call back".into())));
    for (s, m) in [
        ("inbox", Mailbox::Inbox),
        ("sent", Mailbox::Sent),
        ("drafts", Mailbox::Drafts),
        ("trash", Mailbox::Trash),
        ("spam", Mailbox::Spam),
        ("archive", Mailbox::Archive),
        ("anywhere", Mailbox::Anywhere),
        ("Progetti", Mailbox::Named("Progetti".into())),
    ] {
        assert_eq!(p(&format!("in:{s}")), t(Term::In(m)));
    }
    for (s, f) in [
        ("unread", Flag::Unread),
        ("read", Flag::Read),
        ("starred", Flag::Starred),
        ("important", Flag::Important),
        ("muted", Flag::Muted),
        ("snoozed", Flag::Snoozed),
    ] {
        assert_eq!(p(&format!("is:{s}")), t(Term::Is(f)));
    }
}

#[test]
fn field_groups() {
    assert_eq!(
        p("subject:(fattura invoice)"),
        Node::And(vec![
            t(Term::Subject("fattura".into())),
            t(Term::Subject("invoice".into()))
        ])
    );
    assert_eq!(
        p(r#"from:{mario "anna b"}"#),
        Node::Or(vec![
            t(Term::From("mario".into())),
            t(Term::From("anna b".into()))
        ])
    );
    assert_eq!(
        p("subject:(a -b to:c)"),
        Node::And(vec![
            t(Term::Subject("a".into())),
            not(t(Term::Subject("b".into()))),
            t(Term::To("c".into()))
        ])
    );
}

#[test]
fn parens_close_field_values() {
    assert_eq!(
        p("(from:a OR from:b)"),
        Node::Or(vec![t(Term::From("a".into())), t(Term::From("b".into()))])
    );
}

#[test]
fn dates() {
    assert_eq!(p("after:2026/01/31"), t(Term::After(date(2026, 1, 31))));
    assert_eq!(p("after:2026-1-5"), t(Term::After(date(2026, 1, 5))));
    assert_eq!(p("before:31/12/2025"), t(Term::Before(date(2025, 12, 31))));
    // ambiguous: day-first by default (Italian)
    assert_eq!(p("before:03/04/2026"), t(Term::Before(date(2026, 4, 3))));
    // invalid day-first falls back to month-first
    assert_eq!(p("before:12/31/2025"), t(Term::Before(date(2025, 12, 31))));
    assert_eq!(p("older:2020/02/29"), t(Term::Before(date(2020, 2, 29))));
    assert_eq!(p("newer:01.02.2024"), t(Term::After(date(2024, 2, 1))));

    let us = ParseOptions {
        date_order: DateOrder::MonthFirst,
    };
    assert_eq!(
        parse_with("before:03/04/2026", us).unwrap(),
        t(Term::Before(date(2026, 3, 4)))
    );
    assert_eq!(
        parse_with("before:31/12/2025", us).unwrap(),
        t(Term::Before(date(2025, 12, 31)))
    );
}

#[test]
fn bad_dates_error() {
    for bad in [
        "after:2026/13/45",
        "after:yesterday",
        "before:2021/02/29",
        "after:1/2",
        "after:99999/1/1",
        "before:1/1/26",
    ] {
        assert!(
            matches!(parse(bad), Err(ParseError::InvalidDate { .. })),
            "{bad}"
        );
    }
    let msg = parse("after:nope").unwrap_err().to_string();
    assert!(msg.contains("after") && msg.contains("nope"), "{msg}");
}

#[test]
fn sizes() {
    assert_eq!(p("larger:10M"), t(Term::Larger(10 << 20)));
    assert_eq!(p("larger:500k"), t(Term::Larger(500 << 10)));
    assert_eq!(p("smaller:2MB"), t(Term::Smaller(2 << 20)));
    assert_eq!(p("size:1000"), t(Term::Larger(1000)));
    assert_eq!(p("larger:1G"), t(Term::Larger(1 << 30)));
    for bad in [
        "larger:big",
        "larger:M",
        "larger:5T",
        "smaller:99999999999999999999",
        "larger:9999999999999G",
        "larger:-5",
    ] {
        assert!(
            matches!(parse(bad), Err(ParseError::InvalidSize { .. })),
            "{bad}"
        );
    }
}

#[test]
fn ages() {
    let age = |amount, unit| RelativeAge { amount, unit };
    assert_eq!(p("older_than:1d"), t(Term::OlderThan(age(1, AgeUnit::Day))));
    assert_eq!(
        p("newer_than:2w"),
        t(Term::NewerThan(age(2, AgeUnit::Week)))
    );
    assert_eq!(
        p("older_than:3m"),
        t(Term::OlderThan(age(3, AgeUnit::Month)))
    );
    assert_eq!(
        p("newer_than:1Y"),
        t(Term::NewerThan(age(1, AgeUnit::Year)))
    );
    for bad in [
        "older_than:d",
        "older_than:3",
        "older_than:3x",
        "newer_than:99999999999d",
        "older_than:é",
    ] {
        assert!(
            matches!(parse(bad), Err(ParseError::InvalidAge { .. })),
            "{bad}"
        );
    }
}

#[test]
fn deep_nesting_is_an_error_not_a_crash() {
    let deep = "(".repeat(10_000) + "a";
    assert_eq!(parse(&deep), Err(ParseError::TooDeep));
    let ok = "(".repeat(20) + "a" + &")".repeat(20);
    assert_eq!(p(&ok), text("a"));
    // long negation chains are iterative
    let negs = "-".repeat(10_001) + "a";
    assert_eq!(p(&negs), not(text("a")));
}

#[test]
fn never_panics_on_garbage() {
    let samples = [
        "\"",
        "(",
        ")",
        "{",
        "}",
        "-",
        "--",
        ":",
        "::",
        "from:\"",
        "from:(",
        "from:{",
        "subject:()",
        "-()",
        "OR OR OR",
        "NOT NOT",
        "(-)",
        "\u{0}",
        "a\u{200B}b",
        "from:\"\"",
        "is:",
        "in:",
        "label:\"\"",
        "older_than:",
        "(((a OR) b) OR",
        "\"unterminated (paren",
        "{(})",
        "-{-(-\"x",
        "é\"ü(ö)",
        "from:(\"a",
        "|||",
        "\\",
        "%_%",
        "$1",
        "'; DROP TABLE messages; --",
    ];
    for s in samples {
        if let Ok(q) = parse(s) {
            let _ = build_where(&q, 1);
        }
    }
    // every prefix of a tricky query (char boundaries only)
    let q = r#"from:"Mário Rossi" -label:work (subject:fattura OR {a b}) larger:5M after:2026/01/01 “x”"#;
    for (i, _) in q.char_indices() {
        if let Ok(n) = parse(&q[..i]) {
            let _ = build_where(&n, 3);
        }
    }
}

#[test]
fn highlight() {
    let q = p(r#"fattura "conto corrente" -spam from:x OR fattura subject:y {uno due} -(tre)"#);
    assert_eq!(
        highlight_terms(&q),
        vec!["fattura", "conto corrente", "uno", "due"]
    );
    assert_eq!(highlight_terms(&p("--ok")), vec!["ok"]);
}

#[test]
fn location_filter_detection() {
    assert!(has_location_filter(&p("a in:anywhere")));
    assert!(has_location_filter(&p("-(in:trash)")));
    assert!(!has_location_filter(&p("label:inbox")));
}

// ---------------------------------------------------------------- SQL

fn sql(q: &str, first: usize) -> SqlFilter {
    build_where(&p(q), first)
}

fn txt(s: &str) -> SqlParam {
    SqlParam::Text(s.into())
}

const MAILBOX: &str = "EXISTS (SELECT 1 FROM message_mailboxes mm JOIN mailboxes mb ON mb.id = mm.mailbox_id WHERE mm.message_id = m.id AND (mb.role = $N OR lower(mb.name) = lower($N)))";

fn mailbox(n: usize) -> String {
    MAILBOX.replace("$N", &format!("${n}"))
}

fn label(n: usize) -> String {
    format!(
        "({} OR EXISTS (SELECT 1 FROM label_members lm JOIN labels l ON l.id = lm.label_id WHERE lm.msg_key = mm_msg_key(m.message_id_hdr, m.blob_hash) AND lower(l.name) = lower(${n})))",
        mailbox(n)
    )
}

#[test]
fn sql_empty() {
    let f = sql("", 2);
    assert_eq!(f.sql, "TRUE");
    assert!(f.params.is_empty());
    assert_eq!(f.next_placeholder(2), 2);
}

#[test]
fn sql_big_example() {
    let f = sql(
        r#"from:"Mario Rossi" -label:work (subject:fattura OR subject:invoice) larger:5M after:2026/01/01"#,
        2,
    );
    let expected = format!(
        "(m.from_addr ILIKE $2 OR unaccent(m.from_name) ILIKE unaccent($2)) AND NOT COALESCE({}, FALSE) AND (unaccent(m.subject) ILIKE unaccent($4) OR unaccent(m.subject) ILIKE unaccent($5)) AND m.size > $6 AND m.date >= $7::text::timestamptz",
        label(3)
    );
    assert_eq!(f.sql, expected);
    assert_eq!(
        f.params,
        vec![
            txt("%Mario Rossi%"),
            txt("work"),
            txt("%fattura%"),
            txt("%invoice%"),
            SqlParam::Int8(5 << 20),
            SqlParam::Date(date(2026, 1, 1)),
        ]
    );
    assert_eq!(f.next_placeholder(2), 8);
}

#[test]
fn sql_full_text() {
    let f = sql(r#"perché "conto corrente""#, 1);
    assert_eq!(
        f.sql,
        "m.search_tsv @@ websearch_to_tsquery('simple', unaccent($1)) AND m.search_tsv @@ phraseto_tsquery('simple', unaccent($2))"
    );
    assert_eq!(f.params, vec![txt("perché"), txt("conto corrente")]);
}

#[test]
fn joined_words_are_looked_for_by_their_parts_too() {
    let f = sql("www.shop.example", 1);
    assert_eq!(
        f.sql,
        "(m.search_tsv @@ websearch_to_tsquery('simple', unaccent($1)) OR m.search_tsv @@ plainto_tsquery('simple', unaccent($2)))"
    );
    assert_eq!(f.params, vec![txt("www.shop.example"), txt("www shop example")]);
    assert_eq!(sql("-会议", 1).sql.matches(" OR ").count(), 1);
}

#[test]
fn a_word_of_many_pieces_costs_little() {
    assert_eq!(build_where(&parse(&"a*".repeat(300)).unwrap(), 1).params.len(), 1);
    let many: String = (0..300).map(|n| format!("w{n}*")).collect();
    assert_eq!(build_where(&parse(&many).unwrap(), 1).params.len(), 40);
}

#[test]
fn a_star_asks_for_what_begins_so() {
    let f = sql("report_fin*", 1);
    assert_eq!(f.sql.matches("|| ':*'").count(), 2);
    assert_eq!(f.params, vec![txt("report"), txt("fin")]);
    for q in ["*", "o*", "\"fin*\""] {
        assert!(!sql(q, 1).sql.contains(":*"), "{q}");
    }
    assert_eq!(parse("from:mar*").unwrap(), parse("from:mar").unwrap());
    assert_eq!(parse("from:*").unwrap(), Node::empty());
}

#[test]
fn a_wider_query_leaves_excluded_words_and_filters() {
    let wide = |q: &str| crate::widened(&parse(q).unwrap());
    assert_eq!(wide("ordin from:shop -spam to"), Some(parse("ordin* from:shop -spam to").unwrap()));
    assert_eq!(wide("(bill OR invoic)"), Some(parse("(bill* OR invoic*)").unwrap()));
    for q in ["", "from:shop", "\"in order\"", "-word", "ab", "done*"] {
        assert_eq!(wide(q), None, "{q}");
    }
}

#[test]
fn sql_top_level_or_is_parenthesised() {
    let f = sql("a OR b", 5);
    assert_eq!(
        f.sql,
        "(m.search_tsv @@ websearch_to_tsquery('simple', unaccent($5)) OR m.search_tsv @@ websearch_to_tsquery('simple', unaccent($6)))"
    );
}

#[test]
fn sql_nested_groups() {
    let f = sql("a OR (b c)", 1);
    assert_eq!(
        f.sql,
        "(m.search_tsv @@ websearch_to_tsquery('simple', unaccent($1)) OR (m.search_tsv @@ websearch_to_tsquery('simple', unaccent($2)) AND m.search_tsv @@ websearch_to_tsquery('simple', unaccent($3))))"
    );
    let f = sql("-(is:unread OR is:starred)", 1);
    assert_eq!(f.sql, "NOT COALESCE(NOT m.is_seen OR m.is_flagged, FALSE)");
    assert!(f.params.is_empty());
}

#[test]
fn sql_address_operators_escape_like() {
    let f = sql(r"to:100%_off\x cc:c bcc:d filename:.pdf", 1);
    assert_eq!(
        f.sql,
        "EXISTS (SELECT 1 FROM unnest(m.to_addrs) AS x(v) WHERE unaccent(x.v) ILIKE unaccent($1)) AND EXISTS (SELECT 1 FROM unnest(m.cc_addrs) AS x(v) WHERE unaccent(x.v) ILIKE unaccent($2)) AND EXISTS (SELECT 1 FROM unnest(m.bcc_addrs) AS x(v) WHERE unaccent(x.v) ILIKE unaccent($3)) AND EXISTS (SELECT 1 FROM unnest(m.attachment_names) AS x(v) WHERE unaccent(x.v) ILIKE unaccent($4))"
    );
    assert_eq!(
        f.params,
        vec![
            txt(r"%100\%\_off\\x%"),
            txt("%c%"),
            txt("%d%"),
            txt("%.pdf%")
        ]
    );
}

#[test]
fn sql_locations_and_flags() {
    let f = sql(
        "in:inbox in:Progetti in:anywhere is:read is:important has:attachment",
        2,
    );
    assert_eq!(
        f.sql,
        format!(
            "{} AND {} AND TRUE AND m.is_seen AND {} AND m.has_attachments",
            mailbox(2),
            mailbox(3),
            label(4)
        )
    );
    assert_eq!(
        f.params,
        vec![txt("inbox"), txt("Progetti"), txt("important")]
    );
}

#[test]
fn sql_dates_sizes_ages_account() {
    let f = sql(
        "before:2026-02-01 older_than:3m newer_than:2w smaller:500K account:work@x.it",
        1,
    );
    assert_eq!(
        f.sql,
        "m.date < $1::text::timestamptz AND m.date < now() - make_interval(months => $2) AND m.date >= now() - make_interval(weeks => $3) AND m.size < $4 AND m.account_id IN (SELECT id FROM accounts WHERE email ILIKE $5 OR display_name ILIKE $5)"
    );
    assert_eq!(
        f.params,
        vec![
            SqlParam::Date(date(2026, 2, 1)),
            SqlParam::Int4(3),
            SqlParam::Int4(2),
            SqlParam::Int8(500 << 10),
            txt("%work@x.it%"),
        ]
    );
}

#[test]
fn sql_never_contains_user_text() {
    let evil = r#"'; DROP TABLE messages; -- from:"x' OR 1=1 --" subject:$1 label:"a'b" account:"%" in:"'" "phrase'""#;
    let f = sql(evil, 1);
    for frag in ["DROP", "1=1", "a'b", "''"] {
        assert!(!f.sql.contains(frag), "{frag} leaked into {}", f.sql);
    }
    // the only quotes in the SQL are the fixed 'simple' config literals
    assert_eq!(
        f.sql.matches('\'').count(),
        2 * f.sql.matches("'simple'").count()
    );
    assert!(!f.params.is_empty());
}

#[test]
fn placeholder_start_clamped() {
    assert_eq!(
        sql("a", 0).sql,
        "m.search_tsv @@ websearch_to_tsquery('simple', unaccent($1))"
    );
}

#[test]
fn words_are_split_from_filters() {
    let split = |q: &str| {
        let (words, rest) = crate::split_words(&parse(q).unwrap());
        (words, build_where(&rest, 1).params.len())
    };
    assert_eq!(split("electricity bill from:enel"), ("electricity bill".into(), 1));
    assert_eq!(split("bolletta OR fattura"), ("bolletta fattura".into(), 0));
    assert_eq!(split("trip \"flight to Lisbon\" -hotel"), ("trip".into(), 2));
    assert_eq!(split("rent"), ("rent".into(), 0));
    assert_eq!(split("from:a OR rent"), (String::new(), 2));
    assert!(crate::split_words(&parse("from:a").unwrap()).0.is_empty());
}

#[test]
fn an_equals_sign_asks_for_the_whole_value() {
    let f = sql(r#"from:=shop@x.example subject:("=50% off" OR sale) to:= -cc:=a_b@x.example"#, 1);
    let want = ["shop@x.example", "50\\% off", "%sale%", "%=%", "a\\_b@x.example"];
    assert_eq!(f.params, want.map(|s| SqlParam::Text(s.into())));
}
