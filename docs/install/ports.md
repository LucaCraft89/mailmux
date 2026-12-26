---
title: 'Which ports to open'
description: 'The ports of a Mailmux server: what to forward (usually only 443), what stays inside, and what it connects to.'
---

# Ports

**In short:** forward nothing for Mailmux itself. Only your reverse proxy needs
port 443, as for any other website, and with a [Cloudflare Tunnel](./cloudflare)
not even that.

## Into the server

| Port | Who needs it | |
| --- | --- | --- |
| 8080, TCP | Your reverse proxy | Plain HTTP. **Never open it to the internet.** Change it with `MAILMUX_PORT` (Docker) or `MAILMUX_LISTEN` |
| 443, TCP | Everybody | Your reverse proxy. For HTTP/3 also UDP |
| 80, TCP | Everybody | Your reverse proxy: sends people to HTTPS and is often needed for the certificate |

By default Docker opens 8080 only on the machine itself (`MAILMUX_BIND=127.0.0.1`).
With `0.0.0.0` your whole network can reach it.

::: warning Docker and firewalls
Ports that Docker opens pass by `ufw` and `firewalld`. If the proxy runs on
another machine, bind to the address of your internal network
(`MAILMUX_BIND=192.168.1.10`), not to one that the internet can reach.
:::

The database, Ollama, ClamAV and Proton Bridge open no port at all: only the
containers next to them reach them.

## Out of the server

If you filter what leaves your network, allow these from the server:

| Port | For |
| --- | --- |
| 443, TCP | Looking for updates (`api.github.com`, `github.com`), Gmail, Outlook, JMAP, Exchange, push services, sender pictures, calendars, single sign-on, webhooks |
| 993 (or 143), TCP | IMAP |
| 995 (or 110), TCP | POP3 |
| 465 or 587, TCP | Sending through SMTP |
| 53 | Names, also to check signatures (DKIM, DMARC) |
| 123, UDP | Checks its clock every six hours. `MAILMUX_TIME_SERVER=off` turns it off |

Port 25 is not used: mail goes out through your provider.

## Does the internet have to reach it?

| | |
| --- | --- |
| The apps at home | No. A name that only your own network knows is enough, as long as it has HTTPS |
| The apps on the way | Yes, or a VPN such as WireGuard or Tailscale on the phone |
| Signing in to Gmail or Outlook | No, only your browser has to reach the address |
| Outlook mail within seconds | Yes, Microsoft calls the server. Without it Mailmux asks every minute |
| Assistants such as claude.ai | Yes, that company's servers call yours. Programs on your own computer do without |
| Notifications | No, the server calls the push service |
