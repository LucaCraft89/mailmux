---
title: 'Exchange Server client, self-hosted (EWS)'
description: 'Connect a mailbox on your own Exchange Server to Mailmux over EWS, with NTLM or Basic sign-in, live updates and folders. No Outlook needed.'
---

# Exchange Server

For an Exchange server that a company or school runs **itself**: Exchange 2013,
2016, 2019 and Subscription Edition, and others that speak EWS, such as grommunio.

Is your mail at Microsoft 365 or Outlook.com? Then use [Outlook](./outlook):
Microsoft turns EWS off there.

::: warning Experimental
Tested with grommunio's server and against Microsoft's own description of EWS, but not
yet with a real Exchange. Please [report](https://github.com/LucaCraft89/mailmux/issues/new/choose)
what works and what does not.
:::

## Add the account

1. **Add account, IMAP, POP3, JMAP or Exchange**, then **Exchange**.
2. **Server address**: the one of your web mail is enough, `mail.example.com`
   from `https://mail.example.com/owa`.
3. **Username**: often `COMPANY\name`, sometimes the mail address. It is the one
   you sign in to the web mail with.

Mailmux signs in with NTLM where the server offers it, so your password is not sent;
otherwise with Basic, over TLS.

## What works

New mail and changes arrive at once. Reading, flags, moving, deleting, folders,
sending and importing go both ways. Sent mail is in **Sent Items**, deleted mail in
**Deleted Items**.

Calendars, contacts, shared mailboxes and out-of-office replies on the server are not
read.

## A certificate of your own

If your network has its own certificate authority, tell the server to trust it as well.
With Docker, put its certificate (PEM) next to `docker-compose.yml`, and this into
`docker-compose.override.yml`:

```yaml
services:
  mailmux:
    environment:
      SSL_CERT_FILE: /ca.pem
    volumes:
      - ./ca.pem:/ca.pem:ro
```

This holds for every HTTPS server Mailmux talks to: JMAP, CalDAV and CardDAV too.

## Problems

- **The server refused the username or password**: try `COMPANY\name` and the
  mail address. A server that ties sign-ins to its certificate (Extended Protection)
  also answers this when a proxy in between has another certificate.
- **There is no Exchange (EWS) at this address**: the admin may allow EWS only inside
  the network. Try from there, or ask for IMAP.
- **It sends us to another address**: enter that one.
- An account with a second factor needs an app password, if your admin offers them.
