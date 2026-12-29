---
title: 'Security and encryption'
description: 'How a self-hosted Mailmux server protects mail: encryption with a key for each user, what stays readable, separation of users, two-factor login.'
---

# Security

## What is encrypted

| | |
| --- | --- |
| Messages and attachments, passwords and tokens of your mail accounts, two-factor secrets, background pictures, backups | Encrypted, with a key for each user that the master key opens |
| Subjects, senders, the search index with the words of your mail, rules, contacts | **Readable** in the database, or search would not work |
| Passwords for Mailmux | Only a hash (Argon2) |

So put the disk with the database on encrypted storage: LUKS, ZFS encryption, an
encrypted Proxmox storage. Whoever has the machine *and* the master key reads
everything.

## Between users

Every table with user data is protected by PostgreSQL's row-level security: a
mistake in the program still cannot show one user the mail of another. The server
refuses to start as a database superuser, for whom that wall does not exist.

## At the door

- Passwords have at least 12 characters. Guessing is slowed down for each account
  and each address; set [the proxy](../install/proxy#tell-mailmux-about-the-proxy)
  right, or all visitors share one address.
- [Two-factor codes, passkeys](../guide/safety#two-factor-login) and
  [single sign-on](./sso).
- Every new sign-in sends a notice to the user's other devices. **Settings,
  Sign-in and devices**, under your name, lists them and signs them out.
- The setup page works only until the first user exists. Create yours right after
  the installation.

## Opening mail

- Scripts in mail never run. The web app shows mail in a sandboxed frame, the
  other apps in a view with scripts and network access off.
- The **server** fetches remote pictures, without tracking pixels, so senders do not
  learn your address or device, only that a mail was opened. Each user can have
  Mailmux [ask first](../guide/safety#pictures); Spam and likely scams always ask.
- Mailmux checks DKIM signatures, and ARC for mail that Google, Microsoft or Fastmail
  forwarded, and shows [a badge](../guide/safety#the-badge)
  when something about the sender does not add up.
- Office and PDF files are read in a separate process with little memory and no
  network.

## What the server contacts

Your mail providers, plus:

| | Turn it off |
| --- | --- |
| Gravatar, and the web sites of senders for logos | `MAILMUX_AVATARS=off` |
| `time.cloudflare.com`, for the time | `MAILMUX_TIME_SERVER=off` |
| `api.github.com`, once a day, whether there is a new version. It learns the address of your server, nothing else | `MAILMUX_UPDATE_CHECK=off` |
| The push services of your devices. They learn that there is news, not from whom: contents are encrypted and name no sender or subject. What the Android app shows about a message it fetches from your server | Leave notifications off |
| What you set up: calendars, address books, a language model, webhooks, backup copies | |

There are no statistics, no telemetry and no accounts with us.

## Report a problem

Please report security problems
[privately on GitHub](https://github.com/LucaCraft89/mailmux/security/advisories/new),
not in a public issue.
