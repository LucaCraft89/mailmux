---
title: 'Cloudflare Tunnel for a self-hosted mail client'
description: 'Reach Mailmux through a Cloudflare Tunnel, without port forwarding and behind CGNAT, and what you give up for it.'
---

# Cloudflare Tunnel

A small program next to Mailmux keeps a connection to Cloudflare open, and
visitors come in through it. No port forwarding, no fixed address, and it works
behind carrier-grade NAT.

::: warning Know what you give up
Cloudflare ends the encryption and could read what passes: your mail, as you
open it, and the password when you sign in. If that is too much, use a
[reverse proxy](./proxy) of your own or a VPN.
:::

You need a domain that Cloudflare manages (a free account will do).

## 1. Make the tunnel

1. Open [one.dash.cloudflare.com](https://one.dash.cloudflare.com), then
   **Networks, Tunnels** (or **Connectors**), **Create a tunnel**, type
   **Cloudflared**.
2. Give it a name and choose **Docker**. Cloudflare shows a command with a long
   token at its end, starting with `eyJ`. Copy the command; do not run it.

## 2. Give Mailmux the token

::: code-group

```bash [New installation]
# Answer 3 to the first question, then paste the command or the token.
deploy/setup.sh
```

```bash [Mailmux runs already]
# In .env:  COMPOSE_PROFILES=tunnel   (several: COMPOSE_PROFILES=tunnel,ai)
printf '%s\n' 'eyJ...' > secrets/tunnel_token
chmod 644 secrets/tunnel_token
docker compose up -d
```

```bash [Proxmox or no Docker]
# In the machine with Mailmux: install cloudflared as the page of
# Cloudflare shows for Debian, then
sudo cloudflared service install eyJ...
```

:::

The page of the tunnel now says **Healthy** or **Connected**.

## 3. Add the public address

In the tunnel, **Public Hostname** (or **Published application routes**),
**Add**:

| Field | Value |
| --- | --- |
| Subdomain, Domain | `mail` and `example.org` |
| Path | empty |
| Type | `HTTP` |
| URL | `mailmux:8080` with Docker, `localhost:8080` without |

The type is HTTP although the site has HTTPS: it is the way inside your machine.

Set `MAILMUX_PUBLIC_URL=https://mail.example.org` in `.env` if it says something
else, run `docker compose up -d`, and open the address.

## 4. Settings at Cloudflare

- **SSL/TLS, Edge Certificates, Always Use HTTPS**: on.
- **Speed, Rocket Loader**: off, it breaks the app.
- **Caching**: leave it alone. Mailmux says itself what may be kept.
- **Bot Fight Mode**: if the Android or Linux app cannot sign in while the
  browser can, turn it off or add a rule that skips it for this address.
- **Access** (a sign-in page in front): the apps cannot pass it. If you want it
  for the browser, add a bypass for the path `/api`, which leaves little to
  protect. [Two-factor login](../guide/safety#two-factor-login) and
  [single sign-on](../admin/sso) are the better way.

Large attachments work, because the apps send them in pieces: Cloudflare's limit
of 100 MB for one request does not matter.

## Cloudflare without a tunnel

With the orange cloud in front of your own proxy, set the encryption mode to
**Full (strict)**, and add
[Cloudflare's networks](https://www.cloudflare.com/ips/) to
`MAILMUX_TRUSTED_PROXIES` next to `private`, or everybody seems to come from
Cloudflare.
