---
title: 'IMAP and POP3 accounts, app passwords'
description: 'Add iCloud, Yahoo, GMX, your own mail server or any other IMAP and POP3 account to Mailmux: servers, ports, app passwords and own certificates.'
---

# IMAP and POP3

In **Manage accounts, Add account** pick your provider: Mailmux knows the servers
of iCloud, Yahoo, Fastmail, GMX, Libero and others. For the rest choose *Other*
and enter what your provider's help page says.

| | Usual values |
| --- | --- |
| Incoming mail (IMAP) | `imap.example.org`, port `993`, SSL/TLS |
| Outgoing mail (SMTP) | `smtp.example.org`, port `465` with SSL/TLS, or `587` with STARTTLS |
| Username | Your whole address |

**Test** checks both servers before anything is saved.

## App passwords

Many providers do not accept your normal password from mail programs once
two-factor login is on. They want an *app password*, which you create on their
site:

| | |
| --- | --- |
| iCloud | [account.apple.com](https://account.apple.com), Sign-In and Security, App-Specific Passwords |
| Gmail (instead of [the Gmail way](./gmail)) | [myaccount.google.com/apppasswords](https://myaccount.google.com/apppasswords) |
| Yahoo | Account security, Generate app password |
| Fastmail | Settings, Privacy & Security, App passwords |

Outlook.com no longer accepts passwords at all: use [Outlook](./outlook).

## Your own certificate

If the server's certificate is not from a public authority, Mailmux shows its
fingerprint and asks once. When it changes, the account stops and asks again.

## Old servers

Some servers, at universities for example, only know encryption that current software no
longer uses. Mailmux tries the current kind first and then the old one, down to TLS 1.0. The
certificate is checked either way, and the log names the servers: *server only knows old TLS*.
Ask their admins for an update.

## How fast is new mail?

At once if the server supports IDLE, as nearly all do. Otherwise Mailmux looks
every minute (`MAILMUX_POLL_INTERVAL_SECS`).

## POP3

POP3 knows one inbox and nothing else: folders and what you have read then exist
only in Mailmux, and so does your sent mail. Use it when there is no IMAP.

| | |
| --- | --- |
| Leave messages on the server | On by default. Mailmux can delete them after some days |
| Trash | Mail in it for 30 days is deleted for good, on the server too |

::: warning
Sent mail and folders of a POP3 account are nowhere else, and Mailmux's
[backups](../admin/backups) do not hold mail. **Export mail** now and then, or
back up the whole machine.
:::
