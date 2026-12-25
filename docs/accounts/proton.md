---
title: 'Proton Mail in a unified inbox with Bridge'
description: 'Read Proton Mail next to Gmail and your other accounts: how to connect a self-hosted Mailmux server to Proton Mail Bridge.'
---

# Proton Mail

Proton offers no sign-in for other apps. Mailmux reaches Proton accounts through
[Proton Mail Bridge](https://proton.me/mail/bridge), Proton's own program that
decrypts the mail and serves it over IMAP and SMTP. Bridge needs a paid Proton
plan.

Not yet tried with a real Proton account: the container starts and keeps its
settings, and Mailmux was tested against a server with Bridge's folders.

## What you give up

Proton cannot read your mail; this server then can. Bridge holds the keys of
your Proton account in the volume `bridge`, and Mailmux stores the mail as it
does for any other account. Whoever controls this machine can read both. The
volume is not in Mailmux's backups: if it is lost, log in to Bridge again.

## Set up

Only on amd64 machines: Proton has no package for others. The first download is
about 90 MB, the image about 660 MB.

1. Add to `.env` (with other profiles: `COMPOSE_PROFILES=ai,proton`):

   ```bash
   COMPOSE_PROFILES=proton
   ```

2. Log in to Proton. Bridge asks for your password and two-factor code:

   ```bash
   docker compose run --build --rm bridge setup
   ```

   At its prompt type `login`. When it is done, type `info` and keep the username
   and password it shows: these are for Mailmux, and are not your Proton password.
   `telemetry` turns off what Bridge reports to Proton. Then `exit`.

3. Start it:

   ```bash
   docker compose up -d
   ```

4. In Mailmux, add an account, choose **Proton Mail (Bridge)** and enter what
   `info` showed. The server is `bridge`, with ports 2143 and 2025 (not the ones
   `info` shows). Mailmux then asks about a certificate it does not know: Bridge
   made it itself, so trust it.

Bridge first downloads the whole mailbox, which can take hours. Mailmux can only
show what Bridge has.

To change something later, stop Bridge first, since only one can run:
`docker compose stop bridge`, then steps 2 and 3.

## Good to know

- Proton labels appear as folders under `Labels`, own folders under `Folders`.
- `All Mail` and `Starred` are left out: they only repeat mail from other folders.
  Stars still show.
- Bridge keeps itself up to date inside its volume. Proton signs the updates.
- With several addresses in one Proton account, Bridge combines them unless you
  choose split mode (`change mode`); in split mode add each address by itself.
- Bridge on another machine works too: it listens only on that machine, so a
  tunnel has to lead there. Then enter that address in place of `bridge`.
