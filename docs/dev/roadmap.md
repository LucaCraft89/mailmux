---
title: 'Roadmap'
description: 'What works in Mailmux today and what comes next.'
---

# Mailmux roadmap

The full product plan lives in [the plan](https://github.com/LucaCraft89/mailmux/blob/main/docs/dev/plan.md) . This file tracks phases and gates.

## Phase 1: Server foundation (in progress: crates built; end-to-end IMAP sync verified)
- Cargo workspace, provider trait (`mailmux-core`)
- Key custody and envelope encryption (`mailmux-crypto`)
- MIME parsing (`mailmux-mime`), cross-account threading engine (`mailmux-threading`)
- Gmail-style search query parser and SQL builder (`mailmux-search`)
- PostgreSQL schema, migrations, encrypted content-addressed blob store (`mailmux-store`)
- Generic IMAP/SMTP provider, tested against GreenMail and Dovecot (`mailmux-imap`)
- HTTP API server: auth, accounts, sync engine, threads, search (`mailmux-server`)
- Done since: send endpoint, Gmail API provider + OAuth flow (verified against a real Gmail account), Microsoft Graph provider + OAuth flow (verified against a real outlook.com account: large sends through upload sessions, categories as labels, push through Graph subscriptions), POP3 provider (Tier 2, done early: tested against GreenMail and Dovecot, local Sent copies, optional delete-after-N-days), drafts, Web Push / UnifiedPush, Docker Compose deployment (image built and stack verified), TOTP 2FA with recovery codes, password change, conversation actions (archive/trash/spam/move/undo, with bulk select and swipe in the app), folder and label views, keyboard shortcuts, durable remote-action queue, contacts autocomplete, outbox with undo send (configurable delay) and scheduled send, rich composer (Markdown/HTML/plain with toolbar and rendered preview, inline images, attachments), Gmail-style docked compose windows (minimize/full screen), Material 3 Expressive motion, account groups (one inbox per group, `group:` search), synced UI preferences (`/prefs`: merge patches, live `prefs_changed`; appearance sync can be turned off per device).
- Remaining: throughput measurement on target hardware (untrusted certificates: pinned on approval when adding or reconnecting, rotation puts the account in needs_reauth)
- **Gate:** an IMAP account imports, syncs incrementally, survives restart and UIDVALIDITY change; search works; throughput measured on target hardware.

## Phase 2: Tier 1 providers + clients → public beta (in progress: Gmail provider, Flutter web app working end to end)
- Gmail API and Microsoft Graph providers, OAuth wizard, token-health dashboard (sign-in health: reconnect banner, one-tap Reconnect with the account preselected, push alert)
- Flutter app (Android, Windows, web/PWA): inbox, thread view, composer, search, offline cache
- Push (UnifiedPush, FCM, Web Push), outage handling, passkeys, TOTP, single sign-on with OpenID Connect (done; the native apps sign in through the browser)
- **Gate:** apps replace the maintainer's current mail clients.

## Phase 3: Organisation layer
- Rules engine (done: search-query rules with label/move, archive, read, star, trash and spam actions, run at ingest and on demand, a live preview, "Create a rule" from a conversation, and Gmail and Thunderbird filter import), categories (done: Primary, Promotions, Social, Updates and Forums from headers or Gmail's own tabs, as inbox tabs with unread counts), labels overlay (done: Mailmux labels on any account, following the Message-ID, with colours, drawer counts, row chips, a picker and a rule action), contacts (address book done: a Contacts screen with search, names that later mail does not overwrite, add from a message, remove, and vCard import; groups done: named sets of addresses that expand into recipients when their name is typed; CardDAV sync done: reads address books every six hours and, when asked to, writes new contacts, names and addresses back), scheduled/undo send, snooze (done: local, with a Snoozed view, wake-up push and Undo), smart folders (done: a search saved under a name, in the drawer on every device), search inside attachments (done: PDF, Office (also the old .doc, .xls and .ppt), OpenDocument and text files, read in a limited child process, and scanned PDF files and photos with the optional `ocr` image), unsubscribe (done: one click, by email or on the sender's page), remote images (done: on request, fetched and inlined by the server, tracking pixels skipped), trust score (first part done: an explainable badge with its reasons on every opened message, from authentication results, impersonation, links, attachments and the address book; stored at arrival for a list warning, `trust:` in search and rules, and no brand logos on risky mail; our own DKIM check where the server's verdict could be forged; ARC from Google, Microsoft and Fastmail for forwarded mail), spam (allow and block lists done: per address or domain, from a message's menu or Settings, applied as mail arrives and to mail already there; a filter that learns from the user's own mail done: per IMAP or POP3 account, off by default, moves mail to Spam only), backup (done: daily encrypted backup of what the providers cannot give back, one before each upgrade, download from the API, `mailmux restore`)

## Phase 4: Intelligence
- Embeddings + semantic search (done: optional, on the server's own processor through Ollama), summaries of a conversation and drafts (done: on request, with a model the admin picks, on the own server or at a provider), a digest of new mail (done: on request or every day), questions about the mail (done), mail kept from AI outside the server (done: by person, label or account), a second model for writing (done), other AI features, built-in agent (done: looks things up, proposes changes the user confirms), MCP server (done: assistants connect with a key per assistant and can search and read the accounts, or only the labels, picked for them and, where allowed, organise mail, write drafts and ask the user to send a message or delete mail; they connect with a key or by signing in)

## Phase 5: Calendar and extras
- ICS invites (done: shown on the message with time, place and guests, answered from there, and added to a CalDAV, Google or Outlook calendar, on request or automatically from known senders), schema.org bookings and tickets (done), free-text event suggestions (done for common English and Italian lines, without AI); Tier 2 providers (POP3 and JMAP done, JMAP with a token or password; Proton Bridge set up by [Proton Bridge](../accounts/proton.md), not yet tried with a real Proton account; Exchange Server over EWS done, not yet tried with a real one); theming editor (done: any colour, six palettes, contrast, black background, text size, corner shapes, an own background picture and font, themes shared as text, and the colour of the device: wallpaper on Android, accent on Linux and Windows)
