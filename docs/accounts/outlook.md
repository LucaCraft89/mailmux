---
title: 'Connect Outlook.com and Microsoft 365'
description: 'Connect Outlook.com, Hotmail and Microsoft 365 to a self-hosted mail client with your own Microsoft Entra app registration, step by step.'
---

# Outlook and Microsoft 365

Mailmux talks to Outlook.com and Microsoft 365 mailboxes through Microsoft
Graph, with your **own** app registration in Microsoft Entra ID. Nothing is
shared with the Mailmux project, and every server admin registers their own app.

## 1. Prerequisites

`MAILMUX_PUBLIC_URL` is set to the address users open in their browser, e.g.
`https://mail.example.org`. Microsoft redirects back to
`<public url>/api/v1/oauth/microsoft/callback`. It must be HTTPS, except for
`http://localhost`, and only needs to be reachable from the user's browser.

## 2. Register the app (once per server)

1. Open <https://entra.microsoft.com/> → **Applications → App registrations → New registration**.
2. **Supported account types**: pick who may connect mailboxes.
   - Any work, school or personal account → tenant `common` in Mailmux.
   - Personal accounts only (Outlook.com, Hotmail) → `consumers`.
   - Your organisation only → your tenant ID or domain.
3. **Redirect URI**: platform **Web** (not "Single-page application", which
   limits refresh tokens to 24 hours), with the URI shown in Mailmux
   **Administration → OAuth clients → Microsoft**.
4. **Certificates & secrets → New client secret**. Copy the secret's
   **Value** (not its ID). Note its expiry: when it expires, every Outlook
   account stops syncing until you paste a new one.
5. **API permissions → Add → Microsoft Graph → Delegated**: `Mail.ReadWrite`,
   `Mail.Send`, `User.Read`, `offline_access` (plus `openid`, `email`).
   In an organisation an admin may need to grant consent.
6. In Mailmux, **Administration → OAuth clients → Microsoft**: paste the **Application (client) ID**,
   the secret and the tenant.

Users then add accounts from **Accounts → Add Outlook account**.

## 3. Calendar (optional)

To add invitations and bookings from mail to an Outlook calendar:

1. **API permissions → Add → Microsoft Graph → Delegated**: `Calendars.ReadWrite`, and
   `MailboxSettings.Read` for the mailbox's time zone.
2. In the app: **Settings → Calendar → Outlook**. This is a separate consent: accounts
   connected for mail keep working as they are and need not sign in again.

## How it syncs

- Each folder is synced with Graph delta queries, so after the first import only
  changes are fetched. A message's id stays the same when it moves between folders.
- Junk Email and Deleted Items are mirrored too, like Gmail and IMAP accounts,
  so deleted mail is in Mailmux's Trash and a delete can be undone. Deleted
  contacts and calendar entries, which Outlook also keeps in Deleted Items,
  are skipped.
- New mail and changes arrive at once when `MAILMUX_PUBLIC_URL` is an
  `https://` address Microsoft can reach: Mailmux subscribes to change
  notifications for each Outlook account, renews the subscription every few
  days, and still checks every 15 minutes in case a notification is lost.
  A reverse proxy in front of Mailmux must pass `POST /api/v1/hooks/graph`
  and `/api/v1/hooks/graph/lifecycle` through without authentication (each
  notification is checked against a per-subscription secret). With an
  `http://` address, or one Microsoft cannot reach, Mailmux polls every
  `MAILMUX_POLL_INTERVAL_SECS` (default 60) instead; the log says
  "Outlook push unavailable" with Microsoft's reason.
- Outlook categories are labels. A category appears once a message carries
  it (listing the mailbox's categories would need another permission). "Move
  to" a category adds it and leaves the conversation in its folder; open the
  category and use "Remove label" to take it off. Categories are created and
  coloured in Outlook. After upgrading, each folder is re-listed once (no
  bodies are downloaded) so existing messages get their categories.
- Folders can be made, renamed and (when empty) deleted from Mailmux, and Trash and
  Spam emptied: that mail then cannot be brought back in Outlook either.
- Mail cannot be added from a file: Microsoft Graph files every message put in this way as
  a draft. It does not tell how full a mailbox is either.
- Microsoft issues a new refresh token on most refreshes; Mailmux stores each
  one, encrypted, as it arrives.
- Sending goes through Graph (`sendMail`), which keeps a copy in Sent Items.
  A message over about 3 MB is sent as a draft instead: the message without its
  files first, then each file (in chunks, through an upload session, when it is
  over 2 MB), then the draft is sent. The size cap is then the mailbox's own
  (about 20 MB on outlook.com, 35 MB or more on Microsoft 365).
- Bcc recipients are written into the message for Graph to read; Outlook takes
  them out before delivery.

## Troubleshooting

- **`unauthorized_client: The client does not exist or is not enabled for
  consumers`**: either the client ID is wrong (the **Application (client) ID**
  on the app's Overview page, not the *Secret ID* under Certificates &
  secrets, which looks the same), or the app does not accept personal
  accounts. For the latter, set `"requestedAccessTokenVersion": 2` (inside
  `"api"`) and `"signInAudience": "PersonalMicrosoftAccount"` in the app's
  Manifest.
- **"The ability to create applications outside of a directory has been
  deprecated"**: a personal Microsoft account needs a directory first; sign up
  for a free Azure account (app registrations cost nothing).
- **`invalid_client`**: the client secret is wrong or expired. Create a new one
  and save it in Admin.
- **`invalid_grant`** on an account: the user changed their password, revoked
  access, or did not use the account for 90 days. Reconnect it from Accounts.
- **`MailboxNotEnabledForRESTAPI`**: the mailbox is on-premises Exchange or
  otherwise not reachable through Graph; add it as an [Exchange](./exchange) or IMAP account instead.

Mailmux's Graph support is tested against a mock server and was checked live
against a personal outlook.com account (sync, send, read/star, archive,
restore, delete). Microsoft 365 work and school accounts are best-effort.
