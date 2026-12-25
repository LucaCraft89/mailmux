---
title: 'Reverse proxy: what it needs'
description: 'What a reverse proxy in front of Mailmux must do: HTTPS, live updates, long connections and the right headers.'
---

# What the reverse proxy needs

Mailmux speaks plain HTTP on port 8080. A reverse proxy in front of it holds the
certificate and speaks HTTPS with the world. There are step-by-step pages for
[NPM and NPMplus](./npm), [Cloudflare Tunnel](./cloudflare) and
[Caddy, Traefik, nginx, HAProxy](./other-proxies).

::: tip No proxy yet?
Run `deploy/setup.sh` and answer 2: a Caddy next to Mailmux then gets a
certificate by itself. For an installation that exists, put `https` into
`COMPOSE_PROFILES` in `.env`.
:::

## The settings, for any proxy

| | |
| --- | --- |
| Goes to | `http://` and port 8080 of the machine with Mailmux |
| Websockets | Not needed. Leaving them on does no harm |
| Buffering | **Off**, or new mail shows late: `/api/v1/events` is an answer that never ends. Mailmux tells nginx so by itself |
| Read timeout | A minute or more |
| Body size | The usual 1 MB is enough: the apps send large files in pieces |
| Headers | `Host` and `X-Forwarded-For`, which nearly every proxy sends |
| Own sign-in page | None in front of Mailmux: the apps cannot fill it in. Use [single sign-on](../admin/sso) and [two-factor login](../guide/safety#two-factor-login) |
| Path | The root of a name of its own. `example.org/mail` does not work |

## Tell Mailmux about the proxy

Mailmux slows down whoever guesses passwords, by address. Behind a proxy
everybody would share one, so `MAILMUX_TRUSTED_PROXIES` says whose word about the
visitor's address counts:

| | |
| --- | --- |
| `private` | Every proxy in a private network. The setup writes this |
| `192.168.1.5` | Only this one |
| `10.0.0.0/8,2001:db8::/32` | Networks |

Name the proxy itself if you do not trust everybody in your own network: with
`private` somebody there could pretend to come from elsewhere.

## Check it

```bash
curl https://mail.example.org/readyz
```

answers `{"database":"ok"}`. If the app loads but new mail only shows after a
reload, the proxy holds answers back: turn buffering off.
