---
title: 'Backup and restore'
description: 'What the daily encrypted backups of Mailmux hold, how to copy them elsewhere, and how to restore a server.'
---

# Backups

The server backs itself up every 24 hours into `/var/lib/mailmux/backups`
(the `data` volume) and keeps the newest 14. It also takes one before a new
version changes the database. A backup holds only what cannot be downloaded
again from your mail providers: users and their passwords, account sign-ins,
server settings, rules, contacts, labels, notes, account groups, app settings,
drafts, scheduled sends and the attachments those still need. Mail itself is
not in it: after a restore every account syncs again from the provider.

Each file is encrypted with the master key, so it is safe to copy anywhere,
and useless without the key. Keep the key apart from the backups.

| Variable | Default | |
|---|---|---|
| `MAILMUX_BACKUP_DIR` | `/var/lib/mailmux/backups` | Mount another disk or a share here: a backup on the same volume dies with it |
| `MAILMUX_BACKUP_INTERVAL_HOURS` | `24` | `0` turns backups off, including the one before an upgrade |
| `MAILMUX_BACKUP_KEEP` | `14` | Older backups are deleted |

In Administration, Backups an admin can have each backup copied to a WebDAV
folder (Nextcloud, a NAS) or an S3 bucket. Do this unless the backup folder is
on another machine. The newest copies are kept, as many as here; nothing else
there is touched. A copy that fails is tried again every hour, and admins get a
warning after a day.

An admin can list backups, take one now and download one in **Administration,
Backups**, from the API
(`/api/v1/admin/backups`, see [API](../dev/api)), or from the shell:

```bash
docker compose exec mailmux mailmux backup
```

Without Docker, see [Commands](./configuration#commands).

## Restoring

Restore needs the same master key and an empty database.

1. On the new machine, put the old key at `secrets/mailmux_master_key`
   before running `deploy/setup.sh` (it keeps an existing key).
2. Start only the database: `docker compose up -d db`.
3. Restore:
   ```bash
   docker compose run --rm -v "$PWD/mailmux-20261220T030000Z.mmbak:/restore.mmbak:ro" mailmux restore /restore.mmbak
   ```
4. Start the server: `docker compose up -d`. Everyone signs in again, and each
   account downloads its mail again from the provider. Rules do not run on
   that first download. A send that was going out at backup time waits in
   Scheduled as failed, so it is never sent twice without you choosing to.

Without Docker, put the old key at `/etc/mailmux/master.key` before you run the
[installation](../install/native), then stop the server, empty the database it
made, and restore:

```bash
sudo systemctl stop mailmux
```

```bash
sudo -u postgres sh -c 'dropdb mailmux && createdb -O mailmux mailmux && psql -d mailmux -c "CREATE EXTENSION vector; CREATE EXTENSION unaccent; CREATE EXTENSION pg_trgm"'
```

```bash
sudo systemd-run --pipe --wait -q -p User=mailmux -p EnvironmentFile=/etc/mailmux/mailmux.env /usr/local/bin/mailmux restore /var/lib/mailmux/mailmux-20261220T030000Z.mmbak
```

```bash
sudo systemctl start mailmux
```

Snoozed conversations belong to the mail copy, so they are not restored.

Whole-machine snapshots (Proxmox Backup Server, vzdump) are a good second
layer; for those, also keep `secrets/mailmux_master_key` somewhere else.
