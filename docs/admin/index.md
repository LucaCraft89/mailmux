---
title: 'First steps for admins'
description: 'What to do after installing Mailmux: save the master key, set the address, connect Google and Microsoft, invite people.'
---

# First steps for admins

Whoever opens a new server first creates its **administrator**. That is a normal
user who also sees **Administration** at the bottom of the navigation.

## Checklist

1. **Save the master key** away from the server, if you have not yet. The setup
   showed it; it is in `secrets/mailmux_master_key` (Docker) or
   `/etc/mailmux/master.key`.
2. **Turn on two-factor login** for yourself: Settings, your name at the top. Or add a
   passkey there.
3. **Let backups leave the machine**: Administration, Backups, *Copy backups to*.
   See [Backups](./backups).
4. **Connect Google and Microsoft**, if somebody has mail there. You register
   your own app with each once: [Gmail](../accounts/gmail) (about ten minutes),
   [Outlook](../accounts/outlook).
5. **[Create the users](./users)**.
6. **Watch it**: point your monitor to [`/readyz`](./monitoring).

## What is in Administration

| | |
| --- | --- |
| Users | [Create users, reset a password or two-factor login](./users) |
| OAuth clients | [Google](../accounts/gmail) and [Microsoft](../accounts/outlook) for mail and calendars, and [single sign-on](./sso) through Authentik, Authelia, Keycloak, Google ... |
| AI | [The language model for summaries, drafts and the assistant](./ai) |
| Backups | [See, make, download and copy backups](./backups) |

Everything else is a setting of the server: [Configuration](./configuration).

## What an admin cannot see

An admin does not see other people's mail in the app: the database itself keeps
users apart. But whoever controls the *machine* holds the master key and can read
everything. Tell your users that; it is the same with any mail server.
[Security](./security) has the details.
