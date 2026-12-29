---
title: 'Users: add, help, remove'
description: 'Several people on one Mailmux server: create users, help with a lost password, remove them.'
---

# Users

Every person has a user of their own. Nobody can sign up by themselves: you create
them in **Administration, Users, New user**, with an address, a name and a first
password. Give them:

- the address of the server,
- the password, in person or over a channel you trust,
- the [apps](../apps/).

They change the password in **Settings**, under their name, and add
[their mail accounts](../accounts/). The address is only for signing in; it does not
have to be a mailbox in Mailmux.

## What you can do for a user

| In the menu next to the name | |
| --- | --- |
| Set a temporary password | For a forgotten password. Signs them out everywhere |
| Reset two-step verification | For a lost phone without recovery codes. Make sure it is really them who asks |
| Remove user | Deletes the user, their copy of the mail, rules, contacts and settings. The mail at their providers is not touched |

**Administrators** may do all this and change the server's settings. Make a second one, so
that somebody can help you when you forget *your* password.

You cannot see anybody's mail there: [what an admin cannot see](./#what-an-admin-cannot-see).

## Remove somebody

Removing cannot be undone, and older [backups](./backups) still hold their rules, contacts
and account passwords until they are deleted. Mail of POP3 accounts, and mail that is
waiting to be sent, is nowhere else: let the person **Export mail** first.
