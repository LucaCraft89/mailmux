---
title: 'JMAP client for Fastmail and Stalwart'
description: 'Connect Fastmail, Stalwart and other JMAP servers to Mailmux with a token, for mail that arrives at once.'
---

# Fastmail and Stalwart (JMAP)

JMAP is a newer way to talk to mail servers. New mail and changes arrive at once,
and sending needs no second server.

## Fastmail

1. In Fastmail: **Settings, Privacy & Security, Manage API tokens, New API token**.
   Give it access to **Email** and **Email submission**.
2. In Mailmux: **Add account, Fastmail, JMAP**. Paste the token.

## Stalwart and others

Choose **Other, JMAP**, enter the server's address (`https://mail.example.org`)
and either a token or your username and password. The address must be `https`.
