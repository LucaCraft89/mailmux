---
title: 'Nginx Proxy Manager and NPMplus'
description: 'Put Mailmux behind Nginx Proxy Manager or NPMplus: which address to enter, the settings to change, and fixes for common errors.'
---

# NPM and NPMplus

For [Nginx Proxy Manager](https://nginxproxymanager.com) and
[NPMplus](https://github.com/ZoeyVid/NPMplus). The forms are nearly the same.

## 1. Can the proxy reach Mailmux?

| The proxy runs | Scheme, host and port to enter |
| --- | --- |
| In Docker on the same machine | `http`, `mailmux`, `8080`, after the step below |
| On another machine | `http`, the address of the machine with Mailmux, `8080`, and `MAILMUX_BIND=0.0.0.0` in `.env` |
| Mailmux is in a [Proxmox container](./proxmox) | `http`, the address of the container, `8080` |
| NPMplus with `network_mode: host`, same machine | `http`, `127.0.0.1`, `8080` |

**Same machine, both in Docker:** let NPM join Mailmux's network. In the
`docker-compose.yml` of **NPM**:

```yaml
services:
  app:                    # the name of your NPM service
    networks: [default, mailmux]

networks:
  mailmux:
    external: true
    name: mailmux_default
```

then `docker compose up -d` there. No port has to be open for this.

## 2. Add the proxy host

**Hosts, Proxy Hosts, Add Proxy Host.** In the tab **Details**:

| Field | Value |
| --- | --- |
| Domain Names | `mail.example.org` |
| Scheme | `http` |
| Forward Hostname / IP | `mailmux`, or the address from the table |
| Forward Port | `8080` |
| Cache Assets | Off |
| Block Common Exploits | Off: it takes some search queries for attacks |
| Websockets Support | Either |
| Access List | Publicly Accessible |

In the tab **SSL** (NPMplus: **TLS**):

| Field | Value |
| --- | --- |
| SSL Certificate | Request a new certificate |
| Force SSL | On |
| HTTP/2 Support | On |
| HSTS Enabled | On, once everything works |

## 3. New mail at once

Mailmux tells nginx not to hold back its live updates, so there is nothing to
enter. If new mail still shows only after a reload, add this under **Advanced**:

```nginx
proxy_buffering off;
proxy_read_timeout 300s;
```

## NPMplus: things to leave off

- **Authentication** (Authelia, Authentik, tinyauth ...) in front of Mailmux: the
  apps cannot sign in there. Use Mailmux's [single sign-on](../admin/sso) with the
  same provider instead.
- **CrowdSec** may stay on. **AppSec** and **ModSecurity** can take mail for
  attacks, since mail contains HTML; if messages do not send, turn them off for
  this host.
- **Send noindex header** and the like do no harm.

## 4. Check

Open `https://mail.example.org`. For the visitor's real address, `.env` needs
`MAILMUX_TRUSTED_PROXIES=private`, which the setup writes.

| You see | |
| --- | --- |
| 502 Bad Gateway | NPM does not reach Mailmux: host, port, or the network step above |
| 504 Gateway Time-out | A firewall between the two machines |
| The certificate request fails | Port 80 is not forwarded to NPM, or the name points elsewhere. A DNS challenge does without the port |
