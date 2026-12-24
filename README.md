# Mailmux

A self-hosted, multi-user **mail client server**. One Rust server collects every
mailbox you own (Gmail, Outlook, any IMAP account, ...) and serves them to
Flutter apps on Android, Windows and the web as one unified inbox.

It is a client, not a mail server: it never receives mail from the internet,
so you need no MX record, no PTR record and no open SMTP port.

> **Status: works in the browser, no release yet.** Expect changes. The Android and
> Windows apps share the code but have not been tried on devices.
> See [docs/ROADMAP.md](docs/ROADMAP.md) and the full plan in [docs/PLAN.md](docs/PLAN.md).

## Layout

| Crate | Purpose |
| --- | --- |
| `mailmux-core` | Domain ids and the `MailProvider` trait every provider implements |
| `mailmux-crypto` | Master key, per-user envelope encryption, argon2 passwords, TOTP |
| `mailmux-mime` | Tolerant MIME parsing (wraps `mail-parser`) |
| `mailmux-threading` | Cross-account conversation threading engine |
| `mailmux-search` | Gmail-style query parser and parameterised SQL builder |
| `mailmux-store` | PostgreSQL schema (row-level security), blob store |
| `mailmux-imap` | Generic IMAP, POP3 and SMTP provider |
| `mailmux-gmail` | Gmail API provider and Google OAuth helpers (setup: [docs/GMAIL.md](docs/GMAIL.md)) |
| `mailmux-graph` | Microsoft Graph provider for Outlook.com and Microsoft 365, with Entra ID OAuth helpers (setup: [docs/OUTLOOK.md](docs/OUTLOOK.md)) |
| `mailmux-jmap` | JMAP provider (Fastmail, Stalwart) |
| `mailmux-signature` | Checks S/MIME and OpenPGP signatures |
| `mailmux-server` | HTTP API, auth, sync engine (`mailmux` binary); serves the web app |
| `app/` | Flutter client for Android, Windows and web ([app/README.md](app/README.md)) |

## Security model in one paragraph

Raw messages, provider credentials and TOTP secrets are encrypted with a
per-user data key, which is wrapped by the server master key
(`MAILMUX_MASTER_KEY_FILE`). Searchable metadata (subjects, addresses,
snippets, the full-text index with the words of messages and attachments) lives in PostgreSQL **unencrypted** so that
search works; put the database volume on encrypted storage (LUKS, ZFS native
encryption, encrypted Proxmox storage). Every per-user table is protected by
PostgreSQL row-level security, and the server refuses to start as a database
superuser because superusers bypass it.

API reference: [docs/API.md](docs/API.md).

## Running it

See [docs/DEPLOY.md](docs/DEPLOY.md): `deploy/setup.sh https://your-host` then `docker compose up -d`.

## Development

```bash
# Postgres 16 with pgvector, unaccent and pg_trgm; a non-superuser role "mailmux"
cargo test --workspace
MAILMUX_TEST_DATABASE_URL=postgres://mailmux:mailmux@localhost/mailmux cargo test --workspace -- --ignored
```

## Licence

AGPL-3.0-only.
