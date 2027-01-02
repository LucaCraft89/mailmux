//! Runs generated WHERE clauses against a real PostgreSQL to prove they are valid SQL
//! and select the expected rows.
//!
//! Ignored by default. Run with:
//! `DATABASE_URL=postgres://mailmux:mailmux@localhost/mailmux cargo test -p mailmux-search -- --ignored`

use mailmux_search::{build_where, parse, SqlParam};
use sqlx::postgres::{PgArguments, PgPoolOptions};
use sqlx::query::Query;
use sqlx::{Executor, Postgres, Row};
use uuid::Uuid;

const SCHEMA_SQL: &str = r#"
CREATE TABLE accounts (id uuid PRIMARY KEY, email text NOT NULL, display_name text NOT NULL DEFAULT '');
CREATE TABLE mailboxes (id uuid PRIMARY KEY, account_id uuid NOT NULL, name text NOT NULL, role text NOT NULL);
CREATE TABLE messages (
    message_id_hdr text,
    blob_hash text NOT NULL DEFAULT '',
    id uuid PRIMARY KEY,
    user_id uuid NOT NULL,
    account_id uuid NOT NULL,
    thread_id uuid,
    subject text NOT NULL DEFAULT '',
    from_addr text NOT NULL DEFAULT '',
    from_name text NOT NULL DEFAULT '',
    to_addrs text[] NOT NULL DEFAULT '{}',
    cc_addrs text[] NOT NULL DEFAULT '{}',
    bcc_addrs text[] NOT NULL DEFAULT '{}',
    date timestamptz NOT NULL,
    size bigint NOT NULL DEFAULT 0,
    has_attachments boolean NOT NULL DEFAULT false,
    attachment_names text[] NOT NULL DEFAULT '{}',
    is_seen boolean NOT NULL DEFAULT false,
    is_flagged boolean NOT NULL DEFAULT false,
    body text NOT NULL DEFAULT '',
    trust text,
    search_tsv tsvector
);
CREATE TABLE threads (id uuid PRIMARY KEY, muted boolean NOT NULL DEFAULT false, snoozed_until timestamptz);
CREATE TABLE message_mailboxes (message_id uuid NOT NULL, mailbox_id uuid NOT NULL);
CREATE TABLE labels (id uuid PRIMARY KEY, user_id uuid NOT NULL, name text NOT NULL);
CREATE TABLE thread_notes (msg_keys text[] NOT NULL, body text NOT NULL);
CREATE TABLE label_members (label_id uuid NOT NULL, msg_key text NOT NULL);
CREATE FUNCTION mm_msg_key(message_id_hdr text, blob_hash text) RETURNS text LANGUAGE sql IMMUTABLE AS $$ SELECT coalesce(message_id_hdr, 'blob:' || blob_hash) $$;
"#;

fn bind<'q>(
    mut q: Query<'q, Postgres, PgArguments>,
    params: &'q [SqlParam],
) -> Query<'q, Postgres, PgArguments> {
    for p in params {
        q = match p {
            SqlParam::Text(s) => q.bind(s.as_str()),
            SqlParam::Int4(n) => q.bind(*n),
            SqlParam::Int8(n) => q.bind(*n),
            SqlParam::Date(d) => q.bind(d.to_string()),
        };
    }
    q
}

#[tokio::test]
#[ignore = "needs a local PostgreSQL with unaccent and pg_trgm"]
async fn generated_sql_runs_against_postgres() {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://mailmux:mailmux@localhost/mailmux".into());
    let schema = format!("mailmux_search_test_{}", Uuid::new_v4().simple());
    let setup_schema = schema.clone();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .after_connect(move |conn, _| {
            let s = setup_schema.clone();
            Box::pin(async move {
                conn.execute(format!("SET search_path TO {s}, public").as_str())
                    .await?;
                Ok(())
            })
        })
        .connect(&url)
        .await
        .expect("connect");

    pool.execute("CREATE EXTENSION IF NOT EXISTS unaccent")
        .await
        .unwrap();
    pool.execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")
        .await
        .unwrap();
    pool.execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .unwrap();
    pool.execute(SCHEMA_SQL).await.unwrap();

    let result = run(&pool).await;
    pool.execute(format!("DROP SCHEMA {schema} CASCADE").as_str())
        .await
        .unwrap();
    result.unwrap();
}

async fn run(pool: &sqlx::PgPool) -> Result<(), String> {
    let user = Uuid::new_v4();
    let acc_work = Uuid::new_v4();
    let acc_home = Uuid::new_v4();
    let inbox = Uuid::new_v4();
    let trash = Uuid::new_v4();
    let progetti = Uuid::new_v4();
    let lbl = Uuid::new_v4();

    let exec = |sql: String| async move {
        pool.execute(sql.as_str())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    exec(format!(
        "INSERT INTO accounts VALUES ('{acc_work}', 'luca@work.it', 'Lavoro'), ('{acc_home}', 'luca@home.it', 'Casa');
         INSERT INTO mailboxes VALUES ('{inbox}', '{acc_work}', 'INBOX', 'inbox'), ('{trash}', '{acc_work}', 'Cestino', 'trash'),
                                      ('{progetti}', '{acc_work}', 'Progetti', 'custom');
         INSERT INTO labels VALUES ('{lbl}', '{user}', 'work');"
    ))
    .await?;

    // (id, account, subject, from_addr, from_name, to, date, size, attachments, seen, flagged, body, mailbox, label)
    let m1 = Uuid::new_v4(); // fattura from Mario, big, attachment, inbox
    let m2 = Uuid::new_v4(); // invoice, labelled work, trash
    let m3 = Uuid::new_v4(); // perché/città accented body, home account, old
    exec(format!(
        "INSERT INTO messages (id, user_id, account_id, subject, from_addr, from_name, to_addrs, date, size, has_attachments,
                               attachment_names, is_seen, is_flagged, body) VALUES
         ('{m1}', '{user}', '{acc_work}', 'Fattura n. 42', 'mario@rossi.it', 'Mario Rossi', '{{luca@work.it}}', '2026-03-01', 6000000, true,
          '{{fattura_42.pdf}}', false, true, 'In allegato la fattura del conto corrente'),
         ('{m2}', '{user}', '{acc_work}', 'Your invoice', 'billing@acme.com', 'ACME', '{{luca@work.it}}', '2026-02-01', 1000, false,
          '{{}}', true, false, 'Thanks for 100% of your payment'),
         ('{m3}', '{user}', '{acc_home}', 'Città', 'anna@example.com', 'Ánna Bianchi', '{{luca@home.it}}', '2020-01-01', 2000, false,
          '{{}}', true, false, 'Perché non vieni in città?');
         UPDATE messages SET search_tsv =
             setweight(to_tsvector('simple', unaccent(subject)), 'A') ||
             setweight(to_tsvector('simple', unaccent(from_name || ' ' || from_addr)), 'B') ||
             setweight(to_tsvector('simple', unaccent(body)), 'C');
         UPDATE messages SET message_id_hdr = '<m2@test>' WHERE id = '{m2}';
         UPDATE messages SET trust = 'suspicious' WHERE id = '{m2}';
         INSERT INTO message_mailboxes VALUES ('{m1}', '{inbox}'), ('{m2}', '{trash}'), ('{m3}', '{progetti}');
         INSERT INTO label_members VALUES ('{lbl}', '<m2@test>');
         UPDATE messages SET thread_id = id;
         INSERT INTO thread_notes VALUES ('{{<m2@test>,<gone@test>}}', 'Già pagata, chiamare Anna');"
    ))
    .await?;

    let cases: &[(&str, &[Uuid])] = &[
        ("", &[m1, m2, m3]),
        (
            r#"from:"Mario Rossi" -label:work (subject:fattura OR subject:invoice) larger:5M after:2026/01/01"#,
            &[m1],
        ),
        ("fattura", &[m1]),
        ("perche citta", &[m3]),
        ("fattur* corr*", &[m1]),
        ("fatture", &[]),
        ("d'a\\b:c*", &[]),
        ("perché", &[m3]),
        (r#""conto corrente""#, &[m1]),
        (r#""corrente conto""#, &[]),
        ("from:anna", &[m3]),
        ("from:anna OR from:billing", &[m2, m3]),
        ("from:Anna", &[m3]),
        ("to:work.it", &[m1, m2]),
        ("cc:nobody bcc:nobody", &[]),
        ("subject:citta", &[m3]),
        ("label:work", &[m2]),
        ("trust:suspicious", &[m2]),
        ("has:note", &[m2]),
        ("-has:note", &[m1, m3]),
        ("note:gia", &[m2]),
        ("note:\"chiamare anna\"", &[m2]),
        ("note:fattura", &[]),
        // Not worked out yet counts as normal.
        ("trust:normal", &[m1, m3]),
        ("label:inbox", &[m1]),
        ("-label:work", &[m1, m3]),
        ("in:inbox", &[m1]),
        ("in:trash", &[m2]),
        ("in:progetti", &[m3]),
        ("in:anywhere", &[m1, m2, m3]),
        ("is:unread", &[m1]),
        ("is:read", &[m2, m3]),
        ("is:starred", &[m1]),
        ("is:important", &[]),
        ("-is:muted", &[m1, m2, m3]),
        ("has:attachment filename:pdf", &[m1]),
        ("filename:%", &[]),
        ("100%", &[m2]),
        ("before:2021-01-01", &[m3]),
        ("after:01/02/2026", &[m1, m2]),
        ("older_than:1y", &[m3]),
        // Further back than Postgres has dates.
        ("older_than:9000y", &[]),
        ("older_than:2147483647y", &[]),
        ("older_than:2000000000d older_than:900000m older_than:999999999w", &[]),
        ("newer_than:5y", &[m1, m2]),
        ("smaller:1500", &[m2]),
        ("account:home.it", &[m3]),
        ("account:Lavoro", &[m1, m2]),
        ("{fattura invoice}", &[m1, m2]),
        ("-(fattura OR invoice)", &[m3]),
        ("-(-fattura)", &[m1]),
        ("foo:bar", &[]),
        (r#"'; DROP TABLE messages; -- from:"x' OR 1=1 --""#, &[]),
    ];

    for (q, expected) in cases {
        let node = parse(q).map_err(|e| format!("{q}: {e}"))?;
        let f = build_where(&node, 2);
        let sql = format!(
            "SELECT m.id FROM messages m WHERE m.user_id = $1 AND {} ORDER BY m.date DESC",
            f.sql
        );
        let rows = bind(sqlx::query(&sql).bind(user), &f.params)
            .fetch_all(pool)
            .await
            .map_err(|e| {
                format!(
                    "query {q:?} failed: {e}\nSQL: {sql}\nparams: {:?}",
                    f.params
                )
            })?;
        let mut got: Vec<Uuid> = rows.iter().map(|r| r.get::<Uuid, _>(0)).collect();
        let mut want = expected.to_vec();
        got.sort();
        want.sort();
        if got != want {
            return Err(format!(
                "query {q:?}: got {got:?}, want {want:?}\nSQL: {sql}"
            ));
        }
    }
    Ok(())
}
