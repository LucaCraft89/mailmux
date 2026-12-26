---
title: 'Configuration and environment variables'
description: 'All settings of a Mailmux server: environment variables for Docker, Proxmox and Debian, with their default values.'
---

# Configuration

The server reads its settings from environment variables. Everything else, such
as mail accounts, Google and Microsoft, single sign-on or AI, is set in the app.

| Installation | File | After a change |
| --- | --- | --- |
| Docker | `.env` in the folder of Mailmux | `docker compose up -d` |
| Proxmox, without Docker | `/etc/mailmux/mailmux.env` | `systemctl restart mailmux` |

## Basics

| Variable | Default | |
| --- | --- | --- |
| `MAILMUX_PUBLIC_URL` | | The address people open, such as `https://mail.example.org`. Needed for Gmail, Outlook, passkeys, notifications and single sign-on. Passkeys belong to it: after a change people add theirs again |
| `MAILMUX_TRUSTED_PROXIES` | none; the setup writes `private` | Whose word about a visitor's address counts: `private`, addresses, networks, separated by commas. See [Reverse proxy](../install/proxy#tell-mailmux-about-the-proxy) |
| `MAILMUX_POLL_INTERVAL_SECS` | `60` | How often to look for mail where the provider does not announce it |
| `MAILMUX_UPDATE_CHECK` | `on` | `off`: does not look for [new versions](../install/updating) by itself |
| `MAILMUX_AVATARS` | `on` | `off`: the server fetches no logos, Gravatars and site icons, and every sender gets a letter |
| `RUST_LOG` | `info` | More in the log: `debug,sqlx=warn` |

## Disk and backups

| Variable | Default | |
| --- | --- | --- |
| `MAILMUX_DISK_RESERVE_MB` | `1024` | Below this much free space no new mail is fetched. `0` turns that off. See [Disk space](./monitoring#disk-space) |
| `MAILMUX_BACKUP_DIR` | `backups` in the data folder | Another disk or share. See [Backups](./backups) |
| `MAILMUX_BACKUP_INTERVAL_HOURS` | `24` | `0` turns backups off |
| `MAILMUX_BACKUP_KEEP` | `14` | Older ones are deleted |

## Extras

| Variable | Default | |
| --- | --- | --- |
| `MAILMUX_OCR` | off; `eng+ita` in the `-ocr` image | Languages to [read in scans](../install/extras#search-in-scans) |
| `MAILMUX_CLAMAV` | off | `host` or `host:port` of a ClamAV daemon that [checks attachments](../install/extras#virus-scan) |
| `MAILMUX_AI_URL` | off | Ollama, for [search by meaning](./ai) |
| `MAILMUX_EMBED_MODEL` | `embeddinggemma` | Its model |
| `MAILMUX_WEBHOOK_HOSTS` | none | Hosts in your own network that [rules may call](../install/extras#webhooks) |
| `MAILMUX_SMIME_CA_FILE` | | Your company's [certificate authority](../install/extras#own-certificate-authorities-for-signed-mail) |
| `MAILMUX_TIME_SERVER` | `time.cloudflare.com` | Where to [check the clock](./monitoring#clock); `off` for nowhere |

## Only for Docker

| Variable | Default | |
| --- | --- | --- |
| `MAILMUX_IMAGE` | builds its own | The image to run, such as `ghcr.io/lucacraft89/mailmux:beta` |
| `MAILMUX_VARIANT` | `standard` | `ocr` when you build it yourself |
| `MAILMUX_BIND` | `127.0.0.1` | The address of this machine that the port listens on |
| `MAILMUX_PORT` | `8080` | The port |
| `COMPOSE_PROFILES` | none | Extras to start: `https`, `tunnel`, `ai`, `antivirus`, `proton` |

## Set by the installation

You only need these for an installation of your own making.

| Variable | Default | |
| --- | --- | --- |
| `MAILMUX_LISTEN` | `0.0.0.0:8080` | Address and port. In a container leave it |
| `MAILMUX_DATABASE_URL` | `postgres://mailmux:mailmux@localhost/mailmux` | PostgreSQL 16 or newer with pgvector |
| `MAILMUX_DATABASE_PASSWORD_FILE` | | Its password, if not in the address |
| `MAILMUX_MASTER_KEY_FILE` | | A file with the master key, 32 bytes in Base64 (`openssl rand -base64 32`) |
| `MAILMUX_MASTER_KEY` | | The key itself. A file is safer |
| `MAILMUX_DATA_DIR` | `/var/lib/mailmux` | The mail copy |
| `MAILMUX_WEB_DIR` | `/usr/share/mailmux/web` | The web app |
| `MAILMUX_CORS_ORIGINS` | none | For developing the app |

## In a file

Instead of variables you can write `/etc/mailmux/mailmux.toml` (or the file that
`MAILMUX_CONFIG` names). The names are the same in lower case and without
`mailmux_`; variables win over the file. Two settings exist only here:

```toml
public_url = "https://mail.example.org"
trusted_proxies = ["private"]

# Days until a device has to sign in again.
session_days = 90
# Connections to PostgreSQL.
db_max_connections = 20
```

## Commands

`mailmux` alone starts the server.

| | |
| --- | --- |
| `mailmux backup` | Writes a backup now |
| `mailmux restore <file>` | [Restores one](./backups#restoring) into an empty database |
| `mailmux version` | |

With Docker: `docker compose exec mailmux mailmux backup`. Without, the command
needs the settings of the service:

```bash
sudo systemd-run --pipe --wait -q -p User=mailmux -p EnvironmentFile=/etc/mailmux/mailmux.env /usr/local/bin/mailmux backup
```
