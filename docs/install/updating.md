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

## From inside Mailmux

**Administration, Updates** shows which version runs and whether there is a newer one;
a dot marks it for admins. Mailmux looks once a day.

| Installed | Updating |
| --- | --- |
| In a Proxmox container, on Debian or Ubuntu | **Install** does it all |
| With Docker | The page shows the command to run |

A server that comes from 0.1.0-beta.2 or older needs `mailmux-update` once by hand. From
then on the button is there.

### If something goes wrong

Without Docker, the old version and a copy of the database are kept at each update.

- If the new version does not start, the server **goes back by itself**. Nothing is lost.
- If it runs but you do not like it, **Go back** on the same page, or
  `sudo mailmux-update --rollback`, brings the old one back for a week. What you changed
  in Mailmux since the update is lost; your mail is fetched again.

The copy is only made when the update changes the database. It needs as much free space as
the database has now, a quarter more, and half a gigabyte. Without that space the button
changes nothing and says so.

### What the button may do

Mailmux itself cannot change its own program. It leaves one word, `update` or `rollback`,
for a small service that runs as root. That service decides alone what to install: the
newest version from Mailmux's page on GitHub, never an older one, and only if it matches
the checksums published with it. The checksums find a damaged download. They are no
signature: like any install from GitHub, it trusts GitHub and this project.

To do without the button:

```bash
sudo systemctl disable --now mailmux-update.path && sudo rm -r /run/mailmux-update && sudo ln -sf /dev/null /etc/tmpfiles.d/mailmux.conf
```

The next `mailmux-update` by hand brings it back.

## By hand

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

Without Docker, `sudo mailmux-update --rollback` does it for a week after an update.

Otherwise: the database only goes forward, so an older server refuses a newer database.
Restore the backup from before the update: it is named `…-pre-migrate.mmbak`.
See [Restoring](../admin/backups#restoring).
