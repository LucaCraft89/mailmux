---
title: 'Connect Gmail with your own OAuth client'
description: 'Connect Gmail and Google Workspace to a self-hosted mail client: create your own Google Cloud OAuth client, step by step, without weekly sign-ins.'
---

# Gmail

Mailmux talks to Gmail through the Gmail API with your **own** Google Cloud
OAuth client. Nothing is shared with the Mailmux project, and every server
admin registers their own client.

## 1. Prerequisites

- `MAILMUX_PUBLIC_URL` is set to the address users open in their browser,
  e.g. `https://mail.example.org`. Google redirects back to
  `<public url>/api/v1/oauth/google/callback`, so it must be HTTPS and reachable
  from the user's browser (it does not need to be reachable from the internet
  at large, just from the browser).

## 2. Create the OAuth client (once per server)

1. Open <https://console.cloud.google.com/>, create a project (e.g. "Mailmux").
2. **APIs & Services → Library**: enable **Gmail API**.
3. **APIs & Services → OAuth consent screen** (Google Auth Platform):
   - User type **External** (personal Gmail) or **Internal** (your Workspace domain only).
   - Add the scope `https://www.googleapis.com/auth/gmail.modify` (plus `openid`, `email`).
   - Add your own Google addresses as **test users** while setting up.
4. **Credentials → Create credentials → OAuth client ID**, type **Web application**.
   Authorised redirect URI: copy it from Mailmux **Administration → OAuth clients → Google** (it is shown there),
   e.g. `https://mail.example.org/api/v1/oauth/google/callback`.
5. Google then shows **Download JSON**. Upload that file under **Administration → OAuth clients → Google** in
   Mailmux, or paste the client ID and secret there yourself. Delete the file afterwards: it
   holds the secret.

## 3. Publish the app, or tokens expire every 7 days

While the consent screen is in **Testing**, Google expires refresh tokens after
**7 days**, and every Gmail account will flip to "needs re-authentication" weekly.
Click **Publish app** on the consent screen. For a small private server you do
not need verification: users see an "unverified app" warning once (click
*Advanced → Go to …*). `gmail.modify` is a *restricted* scope, so a public,
verified app would need a paid security assessment; that is why each admin uses
their own client.

## 4. Connect an account

In the app: **Accounts → Add Gmail account**, or pick *Gmail* under **Add account**. Consent in the browser window; the
account appears and the first import starts (newest mail first). Large mailboxes
take hours because of Gmail API quotas; the progress is shown per account.

## 5. Google Calendar (optional)

To add invitations and bookings from mail to Google Calendar:

1. **APIs & Services → Library**: enable **CalDAV API**. It is free, needs no Workspace, and
   is a switch of its own next to "Google Calendar API"; Mailmux uses it because the same
   code then serves Nextcloud, iCloud and the others.
2. On the consent screen, add the scope `https://www.googleapis.com/auth/calendar`.
3. In the app: **Accounts → Calendar → Google Calendar** (also in the settings). This is a separate
   consent: the Gmail account keeps its own, and any Google account will do.

Mailmux adds events without their guests, because Google would write to them.
Events that Google itself added from an invitation are left alone.

## Other addresses (Send mail as)

The addresses you have in Gmail under **Settings → Accounts → Send mail as** appear in *From*
by themselves, with their names. Mailmux asks for them at the start and every few hours; one
you remove under **Accounts → ••• → Other addresses** stays away.

If a mail from such an address comes back with *535 Username and Password not accepted*, the
password Gmail keeps for its server is out of date. Correct it in Gmail: **Send mail as →
edit info**. It has nothing to do with Mailmux.

## Notes

- Sync polls Gmail's history every ~30 s. Pub/Sub push is planned, not required.
- Labels are real Gmail labels: changes made in Mailmux show up in Gmail and vice versa.
- Sending goes through the Gmail API, so Gmail keeps the Sent copy.
- Workspace accounts work if the Workspace admin allows third-party apps (best effort).

## Import speed and quota

Since May 2026 Google lets an app fetch about **100 messages a minute** per
account (6,000 "quota units", 60 for each message). That is 6,000 messages an
hour: 20,000 take between three and four hours, 100,000 most of a day. Mailmux
stays just below the limit, takes the newest mail first, and looks for new mail
every half minute meanwhile. Closing the app or restarting the server does not
start the import over.
