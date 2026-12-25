---
title: 'Install on Debian and Ubuntu without Docker'
description: 'Install Mailmux on Debian 13 or Ubuntu 24.04 as a system service with PostgreSQL, with one script.'
---

# Without Docker

For Debian 13 and Ubuntu 24.04: a virtual machine, a server, or a container you
made yourself. It installs PostgreSQL and Mailmux as system services.

```bash
curl -fsSLO https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/install.sh
```

```bash
sudo bash install.sh https://mail.example.org
```

At the end it shows the **master key**. Save it in a password manager or on
paper, away from this machine: without it a backup cannot be opened.

Point your [reverse proxy](./proxy) to port 8080, open your address and create
the admin account.

## What is where

| | |
| --- | --- |
| `/etc/mailmux/mailmux.env` | Every setting. After a change: `systemctl restart mailmux` |
| `/etc/mailmux/master.key` | The master key |
| `/var/lib/mailmux` | The mail copy and the backups |
| `/usr/local/bin/mailmux` | The server |
| `mailmux-update` | [Updates](./updating) it |
| `journalctl -u mailmux -f` | What it is doing |

[Configuration](../admin/configuration) lists all settings.

If the reverse proxy runs on this machine too, set
`MAILMUX_LISTEN=127.0.0.1:8080`, so that nobody else can reach the server
without it.

## The database

Mailmux signs in to PostgreSQL as the system user `mailmux` through a local
socket, so there is no password. To use another PostgreSQL (16 or newer, with
[pgvector](https://github.com/pgvector/pgvector)):

```sql
CREATE ROLE mailmux LOGIN PASSWORD 'choose-one';
CREATE DATABASE mailmux OWNER mailmux;
\c mailmux
CREATE EXTENSION vector;
CREATE EXTENSION unaccent;
CREATE EXTENSION pg_trgm;
```

and set `MAILMUX_DATABASE_URL=postgres://mailmux:choose-one@db.example.org/mailmux`.
The role must not be a superuser: the wall between users is in the database, and
superusers pass it. The server refuses to start with one.

## Extras

| | |
| --- | --- |
| [Search in scans](./extras#search-in-scans) | `apt install tesseract-ocr tesseract-ocr-ita poppler-utils` and `MAILMUX_OCR=eng+ita` |
| [Virus scan](./extras#virus-scan) | `apt install clamav-daemon`, have it listen on a port (`TCPSocket 3310`, `TCPAddr 127.0.0.1`) and set `MAILMUX_CLAMAV=127.0.0.1:3310` |
| [Search by meaning](../admin/ai) | Install [Ollama](https://ollama.com) and set `MAILMUX_AI_URL=http://127.0.0.1:11434` |

## Remove it

```bash
sudo systemctl disable --now mailmux
```

```bash
sudo rm -rf /usr/local/bin/mailmux /usr/local/bin/mailmux-update /usr/share/mailmux /etc/systemd/system/mailmux.service
```

The settings, the mail copy and the database stay until you delete
`/etc/mailmux`, `/var/lib/mailmux` and the database `mailmux`.
