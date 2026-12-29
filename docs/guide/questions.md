---
title: 'Questions: a self-hosted Gmail alternative?'
description: 'What Mailmux is and is not: compared with Gmail, Roundcube and Thunderbird, what it costs, where it runs, and what is encrypted.'
---

# Questions and answers

## What is Mailmux?

A mail client that runs on your own server. It collects the mail of all your accounts into
one inbox and shows it in apps for Android, Linux and Windows and in the browser.

## Is it a mail server?

No. It does not receive mail from the internet and gives you no new address. You need no MX
record and no open port 25. If you do run a mail server, such as Dovecot, Stalwart or
Mailcow, Mailmux reads it [over IMAP](../accounts/imap) or [JMAP](../accounts/jmap).

## Can it replace the Gmail website and app?

For mail, yes: conversations, tabs, labels, snooze, scheduled send, undo send and the same
search operators. Your Gmail address stays at Google, though, and Google still has that
mail. To collect other accounts in one place, see
[Gmail stops checking your other accounts](../accounts/gmail-other-accounts).

## How is it different from webmail such as Roundcube?

Classic webmail is a window onto one mail server. Mailmux keeps a copy of all your accounts
on your server. So one search covers everything, rules and scheduled mail work with every
device off, and it can tell your phone about new mail.

## How is it different from Thunderbird?

Thunderbird is a program on one computer. With Mailmux the accounts, rules, labels and
looks are on the server, the same on every device. If you read mail on a single computer,
Thunderbird is less work.

## Which accounts work?

Gmail and Google Workspace, Outlook.com and Microsoft 365, iCloud, Yahoo, Fastmail, Proton
(through its Bridge), and everything with IMAP, POP3 or JMAP,
and [Exchange servers](../accounts/exchange) of one's own. [Details](../accounts/).

## What does it cost?

Nothing. It is free software under the AGPL 3.0, without a paid version. You need a machine
with about 2 GB of memory.

## Does it run on a Raspberry Pi or a NAS?

On 64-bit ARM and x86-64, wherever Docker runs. [What it needs](../install/#what-you-need).

## Is there an iPhone app?

Not a native one. On iPhone and iPad you put the [web app](../apps/web) on the home screen,
with notifications.

## Do notifications go through Google?

No. The Android app keeps [a connection to your server](../apps/android#notifications) by
itself, or uses [ntfy](../apps/ntfy) or another UnifiedPush app if you prefer. What passes
through such an app says only that there is new mail, encrypted; the Android app then asks
your server whom it is from and shows it.

## Is my mail encrypted on the server?

Messages and attachments are, with a key for each user. Subjects, senders and the search
index are readable in the database, or search would not work.
[What is protected, and what is not](../admin/security).

## Does it send my mail to an AI?

Not unless you set one up. It can run on your own server. [AI features](../admin/ai).

## Is it finished?

It is in beta. Keep [backups](../admin/backups), and report what breaks in an
[issue](https://github.com/LucaCraft89/mailmux/issues).
