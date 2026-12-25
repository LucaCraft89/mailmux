---
title: 'Updating'
description: 'Update a Mailmux server with Docker, on Proxmox or on Debian, and go back if something is wrong.'
---

# Updating

[Releases](https://github.com/LucaCraft89/mailmux/releases) say what is new.
Before a new version changes the database, the server writes a
[backup](../admin/backups) by itself. An update takes about a minute; nothing is
lost while the server is off, because mail waits at your providers.

::: code-group

```bash [Docker]
deploy/update.sh
```

```bash [Proxmox container]
# On the node; 105 is the number of your container.
pct exec 105 -- mailmux-update
```

```bash [Without Docker]
sudo mailmux-update
```

:::

With Docker the script fetches the newest files, takes the newest image (or
builds it) and restarts what changed. If you fixed a version in `.env`
(`MAILMUX_IMAGE=…:0.1.0`), raise the number first.

A certain version without Docker:

```bash
sudo MAILMUX_VERSION=0.1.0 mailmux-update
```

## The apps

| | |
| --- | --- |
| Web | Updates with the server |
| Android | [Obtainium](../apps/android#updates) tells you, or install the new file over the old one |
| Linux, Windows | Download the new version |

The apps and the server need not have the same version. Update the server first.

## Back to an older version

The database only goes forward, so an older server refuses a newer database.
Restore the backup from before the update: it is named `…-pre-migrate.mmbak`.
See [Restoring](../admin/backups#restoring).
