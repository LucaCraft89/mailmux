---
title: 'How it is built'
description: 'The architecture of Mailmux: a Rust server with PostgreSQL and Flutter apps, and how to build them.'
---

# How it is built

One Rust server collects and keeps the mail. Apps written with Flutter show it.

```text
 Gmail API ─┐                                      ┌─ Android
 Microsoft ─┤   ┌───────────────┐   HTTPS + SSE    ├─ Linux
 IMAP/POP3 ─┼──▶│ mailmux       │◀────────────────▶├─ Windows
 JMAP      ─┘   │ axum, tokio   │                  ├─ Web app
      SMTP ◀────│               │◀── MCP ──────────┴─ Assistants
                └──┬─────────┬──┘
          PostgreSQL     encrypted files
      metadata, search   messages, attachments
```

## The server

| Crate | |
| --- | --- |
| `mailmux-core` | Ids, and the `MailProvider` trait that every provider implements |
| `mailmux-imap`, `-gmail`, `-graph`, `-jmap`, `-ews` | The providers: IMAP, POP3 and SMTP; the Gmail API; Microsoft Graph; JMAP; Exchange Server |
| `mailmux-store` | The PostgreSQL schema with row-level security, encrypted files, backups |
| `mailmux-crypto` | Master key, one key for each user, passwords, two-factor codes |
| `mailmux-mime` | Reads mail, however broken, and judges the sender |
| `mailmux-threading` | Which messages are one conversation, across accounts |
| `mailmux-search` | Gmail's query language to SQL |
| `mailmux-signature` | S/MIME and OpenPGP signatures |
| `mailmux-server` | The [HTTP API](./api), sync, push, rules, AI, MCP: the program `mailmux` |

A few decisions:

- **The provider stays the truth.** Mailmux keeps a copy. A change is applied to it at
  once, goes to a durable queue and from there to the provider.
- **The wall between users is in the database.** Queries run with the user's id set, and
  policies on every table do the rest.
- **What search needs is readable, the rest is encrypted.** See
  [Security](../admin/security#what-is-encrypted).
- **One process, one database.** No Redis, no message broker.

## The apps

`app/` is one Flutter project for all of them. Only the body of a formatted mail needs a web
engine: WebView on Android, WebView2 on Windows, a sandboxed frame on the web. On Linux,
WebKitGTK draws it on a hidden page and the app shows the picture, so that it scrolls and
blends in like everything else.

## Build it

You need Rust, Flutter (stable), PostgreSQL 16 or newer with pgvector, and a C compiler, `make`
and `perl` (for OpenSSL, which is built in).

```bash
createuser mailmux && createdb -O mailmux mailmux && psql -d mailmux -c 'CREATE EXTENSION vector; CREATE EXTENSION unaccent; CREATE EXTENSION pg_trgm'
```

```bash
(cd app && flutter build web --release --no-web-resources-cdn && sh tool/web_fonts.sh)
```

```bash
openssl rand -base64 32 > dev.key
```

```bash
MAILMUX_MASTER_KEY_FILE=dev.key MAILMUX_DATA_DIR=./data MAILMUX_WEB_DIR=app/build/web MAILMUX_PUBLIC_URL=http://localhost:8080 cargo run --release -p mailmux-server
```

[app/README.md](https://github.com/LucaCraft89/mailmux/blob/main/app/README.md) has the other
apps.

## Test it

```bash
cargo test --workspace
```

```bash
MAILMUX_TEST_DATABASE_URL=postgres://mailmux:mailmux@localhost/mailmux cargo test --workspace -- --include-ignored
```

```bash
cd app && flutter analyze && flutter test
```

The Rust code is **not** formatted with `cargo fmt`; the Dart code is, with `dart format`.

## This site

In `docs/`, made with VitePress:

```bash
cd docs && npm install && npm run dev
```
