---
title: 'Gmail stops "Check mail from other accounts": what to do'
description: 'Gmail ends "Check mail from other accounts" in January 2027. The alternatives: forwarding, the Gmail app, a mail program, or your own unified inbox.'
---

# Gmail stops checking your other accounts

Gmail on a computer could collect mail from other addresses: **Settings, Accounts and
Import, Check mail from other accounts**. Google is
[ending this](https://support.google.com/mail/answer/16604719), and Gmailify too. New
users can no longer turn it on, and for everybody else it works **until January 2027**.
What was already collected stays in Gmail.

## What you can do

| | Good | Less good |
| --- | --- | --- |
| **Forward** from the other provider to Gmail | Free, and all mail stays in Gmail | Not every provider can. Spam comes along, and some forwarded mail is refused |
| Add the account to the **Gmail app** on the phone | Free, two minutes | Only on the phone, not in Gmail on a computer |
| A **mail program** such as Thunderbird | Free, reads every account | Each computer and phone is set up and searched by itself |
| **Mailmux** | One inbox and one search for all accounts, the same on every device. Rules work while everything is off | You need a server that runs all the time, and somebody who looks after it |

If you have one other address and it can forward, forward it. Mailmux is worth the work
when you have several accounts, want them on several devices, or would rather not have all
of your mail at Google.

## The way with Mailmux

Gmail collected copies. Mailmux works on each mailbox where it is: read, archived and
deleted mail is so at the provider too, and answers leave from the address that was
written to.

1. [Install Mailmux](../install/) on a home server, a NAS or a small rented machine.
2. Add [Gmail](./gmail), then the others with [IMAP](./imap). Accounts that only have
   [POP3](./imap#pop3) work as well.
3. Bring your filters: Settings, **Rules**, takes the file that Gmail exports.
4. In Gmail, remove the old addresses under *Check mail from other accounts*, or new mail
   shows up twice until it ends.
5. [Install the apps](../apps/).

Search works [as in Gmail](../guide/search), with `from:`, `has:attachment` and
`older_than:`.
