---
title: 'Health checks and disk space'
description: 'Monitor a Mailmux server: health endpoints for Uptime Kuma, logs, sync state and disk space.'
---

# Health and disk space

## Is it up?

`docker compose ps` shows each container's health. The server answers
`/healthz` (process up) and `/readyz` (database reachable).

Both need no sign-in, so a monitor such as Uptime Kuma can ask them. Watch
`/readyz`.

In the app, **Manage accounts** shows how each account is doing. An account whose
sign-in stopped working shows a banner with **Reconnect**, and its owner gets a
notification.

A mail server that refuses a password once may only be busy, so Mailmux tries again
after 2, 10 and 20 minutes before it asks the owner. After that it looks every six
hours, and carries on by itself if the server accepts the password again.

## The log

```bash
docker compose logs -f mailmux
```

Without Docker: `journalctl -u mailmux -f`. It holds no mail and no passwords, but
addresses. For more detail set `RUST_LOG=debug,sqlx=warn`.

## Who did what

Mailmux keeps a log of sign-ins and security changes. Each user sees their own in
**Settings**, under their name, **Recent activity**.

## Disk space

A full disk can stop the database, so Mailmux itself leaves 1 GB free. Below
3 GB admins get a warning in the app and as a notification. Below 1 GB no new
mail is fetched and nothing is indexed: mail waits at the provider, everyone
sees why, and Mailmux goes on by itself within about 30 seconds of there being
room again (a quarter more than the limit). Reading, sending and organising mail still work; undoing a move may have
to wait until then. The limit in MB is `MAILMUX_DISK_RESERVE_MB` in `.env`; the
warning comes at three times that, and `0` turns both off.

Only the disk with the `data` volume is watched. Docker keeps the database on
the same disk unless you moved it; if you did, watch that one yourself.

**Settings, Inbox and clean-up, Storage** shows each user what takes the room and finds large and old
mail.

## Clock

A clock that is wrong by more than about 30 seconds refuses two-factor codes
and sends scheduled mail at the wrong time. Mailmux asks a public time server
(`time.cloudflare.com`, UDP port 123) every six hours and shows admins a
warning if the clock is off. It cannot set the clock: containers use the
host's, so turn on time synchronisation there (`timedatectl set-ntp true`).
`MAILMUX_TIME_SERVER` in `.env` names another server, or `off` for none. If
the port is blocked there is no warning.
