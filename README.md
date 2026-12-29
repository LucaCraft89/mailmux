<p align="center">
  <a href="https://lucacraft89.github.io/mailmux/"><img src="docs/public/banner.png" alt="Mailmux: every mailbox, one inbox, your server"></a>
</p>

<p align="center">
  <a href="https://lucacraft89.github.io/mailmux/"><b>Website</b></a> ·
  <a href="https://lucacraft89.github.io/mailmux/install/">Install</a> ·
  <a href="https://github.com/LucaCraft89/mailmux/releases">Download the apps</a> ·
  <a href="https://lucacraft89.github.io/mailmux/admin/">Admin guide</a> ·
  <a href="https://lucacraft89.github.io/mailmux/guide/">User guide</a>
</p>

<p align="center">
  <a href="https://github.com/LucaCraft89/mailmux/actions/workflows/ci.yml"><img src="https://github.com/LucaCraft89/mailmux/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/LucaCraft89/mailmux/releases"><img src="https://img.shields.io/github/v/release/LucaCraft89/mailmux?include_prereleases&label=release&color=228b22" alt="Newest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-228b22" alt="AGPL 3.0"></a>
</p>

Mailmux is a self-hosted mail client: a unified inbox on your own server. It collects Gmail, Outlook,
iCloud, Fastmail, Proton (through its Bridge) and any IMAP, POP3, JMAP or Exchange account, and
shows them as one inbox in native apps for **Android, Linux and Windows** and in the
**browser**.

It is a client, not a mail server: your mail stays at your providers, and you need no MX
record, no open port 25 and no fixed address.

> [!NOTE]
> **Mailmux is in beta.** It works on real mailboxes every day, but expect rough edges, and
> tell us about them in an [issue](https://github.com/LucaCraft89/mailmux/issues).

## What it does

- **One inbox** for all accounts, with tabs, labels, groups of accounts, snooze, reminders,
  undo send and scheduled send
- **Search like in Gmail** (`from:maria has:attachment older_than:1y`), also inside PDF and
  Office files, and by meaning if you like
- **Rules** on the server, with import from Gmail and Thunderbird
- **Sees through fakes**: explains why a sender, a link or a file looks wrong; blocks
  trackers; checks signatures
- **Invitations, tickets and plans** in mail go to CalDAV or Google Calendar
- **Notifications** straight from your server, or through UnifiedPush and Web Push, without Google
- **AI only if you want it**, on your own server or at a company you pick; assistants connect
  through MCP and never send without you
- **Material 3** in any colour, light and dark, with your own fonts and pictures
- **Several users**, kept apart by the database itself; two-factor login, passkeys, single
  sign-on, encrypted backups

| | |
| --- | --- |
| ![The inbox in the dark theme](docs/public/shots/desktop-dark.webp) | ![Writing a message](docs/public/shots/compose.webp) |

## Install

**Docker** (a script asks a few questions):

```bash
git clone https://github.com/LucaCraft89/mailmux && cd mailmux && deploy/setup.sh
```

**Proxmox**, in the shell of the node:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/proxmox.sh)"
```

**Debian 13 or Ubuntu 24.04**, without Docker:

```bash
curl -fsSLO https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/install.sh && sudo bash install.sh https://mail.example.org
```

The [guide](https://lucacraft89.github.io/mailmux/install/) explains each way, with
[NPM and NPMplus](https://lucacraft89.github.io/mailmux/install/npm),
[Cloudflare Tunnel](https://lucacraft89.github.io/mailmux/install/cloudflare),
[Caddy, Traefik and nginx](https://lucacraft89.github.io/mailmux/install/other-proxies) and
[which ports to open](https://lucacraft89.github.io/mailmux/install/ports).

## Development

A Rust server (`crates/`), one Flutter app for every platform (`app/`) and this
documentation (`docs/`).

- [How it is built, and how to build it](https://lucacraft89.github.io/mailmux/dev/)
- [HTTP API](https://lucacraft89.github.io/mailmux/dev/api)
- [Roadmap](https://lucacraft89.github.io/mailmux/dev/roadmap)
- [Contributing](CONTRIBUTING.md), [reporting a security problem](SECURITY.md)

## Licence

[AGPL-3.0-only](LICENSE)
