---
title: 'Install with Docker Compose'
description: 'Install the self-hosted mail client Mailmux with Docker Compose: a setup script asks a few questions, HTTPS included if you like.'
---

# Docker

You need [Docker](https://docs.docker.com/engine/install/) with the Compose
plugin, and `git`.

## Set up

```bash
git clone https://github.com/LucaCraft89/mailmux && cd mailmux
```

```bash
deploy/setup.sh
```

The script asks how people will reach Mailmux and which extras you want:

```text
How will people reach it?
  1  I have a reverse proxy already (NPM, NPMplus, Caddy, Traefik, nginx ...)
  2  Set up HTTPS for me: a domain name points to this machine, ports 80 and 443 are open
  3  Through a Cloudflare Tunnel, no open port
  4  Only on this computer, to try it out
```

It then downloads Mailmux and shows the **master key**.

::: danger Save the master key now
Put it in a password manager or on paper, away from this machine. It opens the
stored passwords and your backups. Without it a backup is worthless.
:::

Start it:

```bash
docker compose up -d
```

Open your address and create the admin account. With way 1, set up the
[reverse proxy](./proxy) first; it goes to port 8080 of this machine.

## What the script made

| | |
| --- | --- |
| `.env` | Every setting, with a comment. Change it with any editor, then run `docker compose up -d` |
| `secrets/` | The master key and the database passwords |

It never changes either of them once they are there, so running it again is safe.
[Configuration](../admin/configuration) lists all settings.

## Without questions

For scripts and other tools. This one builds Mailmux on your machine, which
takes a while and about 10 GB of disk:

```bash
deploy/setup.sh https://mail.example.org
```

This one takes the ready-made image:

```bash
MAILMUX_IMAGE=ghcr.io/lucacraft89/mailmux:beta deploy/setup.sh https://mail.example.org
```

## Images

`ghcr.io/lucacraft89/mailmux` runs on x86-64 and ARM (64 bit).

| Tag | |
| --- | --- |
| `beta` | The newest version, test versions included |
| `latest` | The newest finished version. There is none until the beta is over |
| `0.1.0` | Stays at that version |
| `beta-ocr`, `latest-ocr`, `0.1.0-ocr` | The same, and [reads scans](./extras#search-in-scans) |

The containers run as an unprivileged user on a read-only file system. Mail is
in the volume `data`, the database in `db`.

## Everyday commands

| | |
| --- | --- |
| Is everything up? | `docker compose ps` |
| What is it doing? | `docker compose logs -f mailmux` |
| Stop, start | `docker compose stop`, `docker compose up -d` |
| [Update](./updating) | `deploy/update.sh` |
| [Back up now](../admin/backups) | `docker compose exec mailmux mailmux backup` |

## Portainer, Dockge, Unraid and others

Run the setup in a shell as above and point the tool to the folder, or let it
manage the stack it finds. The files in `secrets/` and `deploy/` are part of the
stack, so pasting only `docker-compose.yml` into a web form is not enough.

## Remove it

```bash
docker compose down
```

Adding `-v` also deletes the mail copy, the database and the backups in the
volumes. The mail at your providers is not touched.
