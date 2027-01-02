---
title: 'Troubleshooting'
description: 'Mailmux does not start, shows 502 Bad Gateway, or new mail comes late? What the messages in the log mean and what to do.'
---

# Troubleshooting

Start with the log: `docker compose logs --tail 100 mailmux`, or without Docker
`journalctl -u mailmux -n 100`.

## The server does not start

| The log says | |
| --- | --- |
| something about the **master key** | `secrets/mailmux_master_key` is missing, empty or not 32 bytes in Base64. Put back the one you saved. A new key cannot open the old data |
| **superuser** | The database role is a superuser. Use an ordinary one: [the database](../install/native#the-database) |
| **PoolTimedOut**, *connection refused* | PostgreSQL is not up, or address and password do not match. After changing `secrets/`, the database still has the old password |
| the database is **newer** than this version | You went back to an older version: [see here](../install/updating#back-to-an-older-version) |

## I cannot open the page

| You see | |
| --- | --- |
| 502 Bad Gateway | The proxy does not reach Mailmux. On the machine with Mailmux, `curl http://127.0.0.1:8080/healthz` must answer `ok`; then check host and port in [the proxy](../install/npm) |
| Nothing at all | DNS or port forwarding. Try from a phone without Wi-Fi: some routers do not let you reach your own public address from inside |
| A white page after an update | Reload with Ctrl+Shift+R |

## New mail comes late

- **The app shows it only after a reload**: the proxy holds back live updates.
  [Turn buffering off](../install/proxy).
- **It comes after a minute**: normal for POP3 and Gmail, and for Outlook when
  Microsoft cannot reach your server. IMAP servers with IDLE announce mail at once.
- **To see why**: pull the list down, or on a computer press the round arrow above it.
  Mailmux asks the provider at once and says when an account cannot be reached, needs a new
  sign-in, or is still importing older mail.
- **Not at all**: look at **Manage accounts**. An account that needs a new sign-in
  shows **Reconnect**. Below the [disk reserve](./monitoring#disk-space) nothing is
  fetched.
- **One message or folder is missing**: the mail server could not hand it over. Mailmux gets
  the rest and asks for that one again, a folder at each sync and a message some hours later.
  *Settings → Accounts* shows how many are missing.
  The server's log says which: *cannot hand over this message* or *refuses this folder*.

## Accounts

| | |
| --- | --- |
| Gmail needs to be connected again every week | The Google app is still in *Testing*: [publish it](../accounts/gmail) |
| All Outlook accounts stopped at once | The client secret expired. [Make a new one](../accounts/outlook) |
| The password is refused although it is right | Gmail, iCloud, Yahoo, Fastmail and others want an [app password](../accounts/imap#app-passwords) |
| Certificate not trusted | The server has one of its own. Mailmux shows its fingerprint and asks; it asks again when it changes |
| The first import takes hours | That is normal for large mailboxes, newest mail comes first. You can use Mailmux meanwhile |

## Notifications do not come

See [Android](../apps/android#they-do-not-come), [ntfy](../apps/ntfy#it-does-not-work) and
[Web and iPhone](../apps/web#notifications) for browsers.

## I forgot my password

An admin sets a temporary one under **Administration, Users**. If you are the
only admin, there is no way in from outside, on purpose. Ask in an
[issue](https://github.com/LucaCraft89/mailmux/issues) rather than editing the
database.

## Ask for help

**Settings, About, Report a problem** opens the form on GitHub with the versions, your
system and the kinds of your accounts filled in, and shows them to you first. Add what
went wrong, how you installed it, and the lines from the log. **Read the lines first**:
they hold no mail, but addresses. If the app does not open,
[write the report here](https://github.com/LucaCraft89/mailmux/issues/new/choose).
