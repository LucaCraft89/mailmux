# Mailmux: self-hosted unified mail client, project plan

Dec 18, 2026 · @Luca

## Vision and scope

One Rust server collects every mailbox you own, and Flutter apps on Android, Windows and the web show them as a single Gmail-quality inbox. It is a mail client, not a mail server: it never receives mail from the internet, so it needs no MX record, no PTR record and no open SMTP port.

**In scope**

- Multi-user server, self-hosted in Docker or a Proxmox LXC, published as open source (AGPL-3.0).
- Providers: Gmail, Outlook and Microsoft 365, generic IMAP, POP3 and SMTP, plus Proton (through Bridge), JMAP and presets.
- Conversations, labels, rules, full-text search, contacts, drafts, scheduled send, Markdown composer and signatures.
- AI features, an MCP server for external agents, and calendar import from ICS files and email bodies.
- Material 3 Expressive clients with fully customisable, synced themes.
- Clean behaviour when the server reboots, crashes or loses a provider login.

**Non-goals**

- Hosting domains or receiving mail directly.
- A hosted public service run for strangers.
- A native iOS app: iPhones use the web app installed as a PWA, with Web Push, which iOS supports only for apps added to the Home Screen.
- End-to-end encrypted mail (OpenPGP or S/MIME) in v1: signature checks come first, key handling later.

## Decision log

Thirty-one decisions are fixed; each row says what was chosen and the reason or the cost.

| Area | Decision | Reason or cost |
| --- | --- | --- |
| Audience | Open source on GitHub; every secret and OAuth app is set in the web UI | Nothing hardcoded, so publishing costs nothing extra |
| Client | Flutter for Android, Windows and web | One codebase; Expressive widgets and the HTML-email view need custom work |
| Reachability | Server is proxy-agnostic (NPMplus, Caddy, Traefik, Cloudflare Tunnel) | Cloudflare Tunnel sees mail in plaintext and caps upload size |
| Push | UnifiedPush with FCM fallback | Wake-up pings carry no mail content |
| Server language | Rust | Fast and safe; IMAP crates are less mature than Go or Node ones |
| Extensibility | Built-in provider modules behind one trait, runtime toggles, data-driven presets; out-of-process extension API later | Rust has no stable plugin ABI; most providers are config, not code |
| Database | PostgreSQL with pgvector | One required dependency for search and embeddings |
| Threading | Own engine, merging threads across accounts | Gmail, Exchange and IMAP thread IDs disagree |
| Storage | Full mirror of mail, encrypted at rest | Instant search and AI; costs disk and backups |
| Labels | Write back where the provider can store them, overlay otherwise | Gmail gets real labels, plain IMAP gets folder moves |
| Outages | Shutdown and startup push, client heartbeat, optional external watchdog | A crashed server cannot announce itself |
| Key custody | Server master key from a secret or key file | Unattended reboot recovery |
| Gmail sync | Gmail API with history polling; Pub/Sub push optional | Avoids IMAP quirks and Pub/Sub setup |
| Outlook sync | Microsoft Graph, IMAP XOAUTH2 fallback | Many tenants disable IMAP; EWS is retired |
| Provider tiers | Tier 1 (maintainer-tested): Gmail, Outlook, IMAP/SMTP. Tier 2 (community-tested): POP3, Proton Bridge, JMAP, presets, on-prem EWS | Only Tier 1 can be tested by the maintainer |
| OAuth setup | Guided wizard plus token-health dashboard | Google apps in Testing expire tokens after 7 days |
| Rules | Structured rule engine plus automatic categories | Server-side at ingest, with Gmail and Thunderbird filter import |
| Scheduled send | Server scheduler, Outlook native deferral, overdue policy | Gmail has no scheduled-send API |
| Contacts | Editable address book, groups, sync, Gravatar proxy, BIMI and favicons | Write-back to providers comes later |
| Composer | WYSIWYG with Markdown shortcuts and a raw toggle | Plain-text part generated from Markdown source |
| AI features | Classify and extract, summaries and drafting, semantic search, built-in agent | Per-task model routing and per-label cloud-privacy rules |
| Agent access | MCP server plus built-in agent; read, draft and organise; send needs approval | Prompt injection through mail content |
| Calendar | ICS auto-add; body-parsed events as suggestions | Wrong dates must not enter the calendar silently |
| Spam and trust | Explainable trust score plus learning from your reports; Rspamd optional | Providers already did connection-time checks |
| Login | Passkeys, password plus TOTP, OIDC, admin/user separation, audit log | The login page is the main attack surface |
| Theming | Full theme editor, synced, per-device overrides | Transparency is platform-specific |
| Licence | AGPL-3.0 for server and client | Blocks closed hosted forks |
| Accounts | Personal accounts first; Google Workspace and Microsoft 365 are best-effort | Tenant policies vary, and only personal accounts can be tested |
| Hardware | CPU-only server; embeddings run locally, generation goes to cloud providers or a remote Ollama | Old server hardware has no GPU, at most an iGPU |
| Backup | Scheduled encrypted backup of the irreplaceable data only; the mail mirror rebuilds from the providers | Small and fast; the master key is stored apart from the backup |
| iOS | Web app installed as a PWA; no native iOS app planned | Matches your Android and Windows devices; revisit if iPhone users join |

## Architecture overview

Clients and agents reach the server only through your reverse proxy, and only the server talks to providers, push services, AI models and the calendar.

*Diagram: One server syncs every provider and every client talks only to it (architecture · 4 clients, one server, 4 provider groups, 3 outside services)*

Solid provider boxes are the maintainer-tested paths; the dashed box holds community-tested modules.

## Providers, sync and first-run import

Three providers are maintainer-tested (Tier 1); every other provider ships labelled experimental until someone from the community confirms it works. Each provider is a built-in module that an admin can switch on or off at runtime from the web UI.

**Account scope.** Development and testing cover personal accounts: Gmail, outlook.com and generic IMAP. Google Workspace and Microsoft 365 tenants work on a best-effort basis and are labelled community-tested, because admin consent rules and disabled IMAP vary by tenant. Phase 1 must confirm that Graph delta sync and deferred delivery work on personal outlook.com accounts; if they do not, those accounts use IMAP XOAUTH2 and the server holds scheduled mail itself.

| Provider | Transport | Sign-in | Tier |
| --- | --- | --- | --- |
| Gmail | Gmail API, history polling every 30 to 60 s, optional Pub/Sub push | OAuth, admin’s own Google app | 1 |
| Outlook and Microsoft 365 | Microsoft Graph delta sync, optional webhooks; IMAP XOAUTH2 as fallback | OAuth, admin’s own Entra app | 1 |
| Generic IMAP and SMTP | IMAP IDLE, CONDSTORE and QRESYNC where offered; SMTP submission | Password, app password or XOAUTH2 | 1 |
| POP3 | UIDL fetch, leave on server by default; folders and flags kept in Mailmux only | Password | 2 |
| Proton | Proton Mail Bridge sidecar container exposing local IMAP and SMTP; Proton has no OAuth or third-party API | Bridge credentials | 2 |
| JMAP | Fastmail, Stalwart and other JMAP servers | Token or OAuth | 2 |
| Presets | iCloud, Yahoo, Fastmail, GMX, Libero and similar, defined as data files (hosts, auth, quirks) | Per preset | 2 |
| On-prem Exchange | EWS only; Exchange Online [blocks EWS from October 2026 and shuts it down on April 1, 2027](https://techcommunity.microsoft.com/blog/Exchange/exchange-online-ews-your-time-is-almost-up/4492361), while on-premises Exchange Server is unaffected | Password or NTLM | 2 |

Continuous integration runs the IMAP, POP3 and JMAP paths against Dovecot, Stalwart and GreenMail containers, so Tier 2 modules get automated coverage even without real accounts. Proton Bridge cannot be tested this way. ActiveSync is not planned.

**First-run import.** A new account imports all available history, newest first, so the inbox is usable within minutes.

- The import is resumable and throttled to stay inside Gmail API quotas and Graph throttling limits; a large mailbox takes hours, with a progress view per account.
- The setup screen shows an estimated disk use before the import starts.
- Spam and Trash are included or skipped by a per-account toggle.
- After the import, sync runs incrementally: history IDs for Gmail, delta tokens for Graph, UID ranges for IMAP.

**Sending.** Mail leaves through the account that owns the identity: Gmail API, Graph or SMTP submission, so the provider keeps its own Sent copy. Each account can hold several identities and aliases, and a reply defaults to the address that received the original.

**Sign-in health.** The guided wizard walks the admin through creating the Google and Microsoft apps with exact scopes and redirect URLs. A Google app left in Testing expires refresh tokens every 7 days, so the wizard tells the admin to publish it to production unverified. A token-health dashboard flags any account that needs re-authentication, sends a push alert, and keeps cached mail readable meanwhile.

## Storage, threading and search

The server keeps a full encrypted mirror of every mailbox, but the mirror is rebuildable; the data that cannot be rebuilt is what you add on top.

**Storage**

- Raw messages are stored once, content-addressed and deduplicated, on disk or an S3-compatible store. Parsed headers, bodies, threads, labels and the search index live in PostgreSQL.
- Everything is encrypted at rest with per-user data keys wrapped by the server master key.
- The provider stays the source of truth for message state. A lost mirror re-syncs from the providers.
- Irreplaceable data, which backups must cover: overlay labels, rules, contacts, drafts and scheduled sends not yet delivered, settings and themes, and OAuth tokens.

**Backup**

- The server writes a scheduled, encrypted backup of the data that cannot be rebuilt: overlay labels, rules, contacts, drafts and pending scheduled sends, settings, themes and tokens. The mail mirror rebuilds from the providers, so this backup stays small; an option adds the full mirror.
- Targets: a local folder, an S3-compatible bucket or WebDAV (done; SFTP is not), with retention rules and a verify-and-restore test in the admin UI.
- The master key is backed up separately: shown once at setup as a recovery key and never stored beside the backup.
- Whole-container snapshots (Proxmox Backup Server or vzdump) are a second layer, not a replacement.

**Threading**

- One canonical engine builds conversations from Message-ID, References and In-Reply-To, with a guarded subject fallback (same participants, close in time). Provider thread IDs are hints only.
- Threads merge across accounts, so a conversation held in Gmail and Outlook shows once in the unified inbox.
- Sent mail is part of the thread. Quoted text collapses, each message expands on its own, and you can split or merge threads by hand.
- Thread-level actions: archive, label, star, mute, snooze, delete, mark read.

**Search**

- Gmail-style operators: `from:`, `to:`, `cc:`, `subject:`, `has:attachment`, `filename:`, `label:`, `in:`, `is:unread`, `before:`, `after:`, `larger:`, plus quoted phrases, `OR` and `-` exclusion, and an `account:` filter.
- Fields searched: subject, body, sender, recipients, and text extracted from attachments (PDF, Office, plain text).
- PostgreSQL full-text search with per-message language detection (Italian and English first), accent folding, and trigram matching for partial addresses.
- Semantic search through pgvector runs as a second mode alongside keyword search. Saved searches become smart folders.

## Mail features

The feature set matches Gmail’s daily workflow, with the organisation layer running on the server so every client sees the same result.

**Rules and categories**

- A structured rule engine runs at ingest: conditions (sender, recipients, subject, body, headers, attachments, account, AI category, trust score) lead to actions (label, move, archive, star, mark read, notify, call a webhook).
- Forwarding to another address is an action that stays off by default, because a bad rule can leak mail or loop.
- Automatic inbox categories (Primary, Updates, Promotions, Social and your own) come from headers such as List-Unsubscribe and Precedence, sender patterns and the AI classifier.
- Gmail filter XML and Thunderbird filters can be imported; rules can be tested against past mail before they are enabled.

**Labels**

- Gmail accounts get real labels. IMAP accounts get real folder moves for single-folder actions. Extra labels on IMAP and POP3 accounts live in a server overlay, marked as such in the UI.

**Composer and signatures**

- WYSIWYG editor with Markdown shortcuts and a raw-Markdown toggle. Every message goes out as multipart/alternative, with the plain-text part generated from the Markdown source.
- Signatures belong to an identity, support variables, differ between new mail and replies, and append automatically.
- Drafts autosave on the server and sync to the provider’s Drafts folder, so a draft started on the phone finishes on Windows.

**Scheduled send, undo send and snooze**

- The server scheduler sends at the chosen time with every client switched off. Outlook accounts hand the message to Exchange for native deferred delivery.
- If the server was down at send time, mail within a set lateness window goes out immediately; mail later than that waits for your confirmation.
- Undo send holds a message for a configurable delay. Snooze hides a thread and returns it at a chosen time.

**Contacts**

- An editable address book fed by sent and received mail, with ranked autocomplete, duplicate merging, groups and distribution lists.
- Import from Google, Microsoft and CardDAV; write-back to CardDAV is a switch, off by default.
- Avatars: opt-in Gravatar through a server-side proxy and cache, BIMI logos for DMARC-verified senders, provider photos, domain favicons, initials as the fallback.

**Attachments and safe viewing**

- Remote images are blocked by default and loaded through a server proxy on request, which also strips tracking pixels. HTML mail renders in a sandboxed view with scripts removed.
- Attachments are previewed in-app (pictures, PDF, and the text of Office and text files), searchable by name and content, and scanned by an optional ClamAV sidecar when a message is opened and when a file is taken out.
- One-click unsubscribe uses the List-Unsubscribe headers when a sender provides them.

**Everyday polish**

- Keyboard shortcuts, multi-select, bulk actions, per-account colours, a unified inbox plus per-account views, and Italian and English interface languages from the first release.

## AI, agent access and calendar

AI is optional, runs on models you choose, and never gets more authority than you grant it. The main design risk is prompt injection: any incoming email can contain text written to hijack an agent that reads it.

**Model backends**

- One adapter for OpenAI's chat API: Ollama, vLLM, llama.cpp, LM Studio, OpenRouter, OpenAI, and Anthropic and Gemini through their compatible addresses.
- Per-task routing: a small local model for classification and embeddings, a stronger one for drafting and the agent.
- A privacy rule per account, label or sender can force local-only processing, so mail marked sensitive never reaches a cloud model.

**Running on a server without a GPU**

- Default split: embeddings and classification run on the server’s CPU; summaries, drafting and the agent use a cloud provider or an Ollama instance on another machine, such as a desktop with a GPU on your LAN or VPN.
- Embeddings use a small multilingual model. During the first import they run at low priority on truncated message text and skip bulk senders, so keyword search works at once and semantic search fills in over hours or days.
- Categories and spam need no language model in the common case: header rules plus a small classifier trained on your own labels over the embeddings. A language model is an optional extra.
- Small local models (roughly 1B to 4B parameters, approximate) handle short summaries and extraction through Ollama but are slow on a CPU. Long drafting and the agent belong on a stronger cloud or remote model.
- A per-label rule that forces local-only processing still applies; the UI says when it means slower or reduced results.
- Phase 1 measures real throughput and memory use on the target server before the docs promise any sizes.

**AI features**

| Feature | What it does | Model need |
| --- | --- | --- |
| Classify and extract | Categories, spam assist, receipts, tracking numbers, unsubscribe detection, event extraction | Small local model is enough |
| Summaries and drafting | Thread summaries, daily digest, replies and drafts in your writing style | Stronger model |
| Semantic search and ask my mailbox | Embeddings in pgvector, answers that cite the source messages | Embedding model plus chat model |
| Built-in agent | Chat inside the app that searches, reads, drafts and organises mail | Tool-calling model |

**Agent access**

- An MCP server on the backend lets Claude, ChatGPT, Gemini and other MCP clients connect, using OAuth-scoped tokens you can revoke per agent. The built-in agent uses the same tools and the same limits.
- Agents can search, read, draft, label and archive. Sending, forwarding, deleting and changing rules always wait for your approval, delivered as a push notification.
- Email content reaches the model as fenced, untrusted data. Tokens can be limited to certain accounts and labels, are rate-limited, and every agent action lands in the audit log.

**Calendar**

Google Calendar comes first; Outlook calendar and CalDAV follow through the same adapter. Events reach the calendar through three layers, from most to least reliable.

1. **ICS invites and attachments.** Standard iTIP messages (request, update, cancel, reply) are parsed deterministically. Invites from trusted senders are added automatically, RSVPs are sent from the right identity, and updates and cancellations edit the original event by its UID.
2. **Structured markup in HTML mail.** schema.org events and reservations (flights, hotels, restaurants) are read directly from the message.
3. **Free text in the body.** Casual, hand-written lines count too, such as “see you at Marco’s on Friday at 8” or “ci vediamo da Marco venerdì alle 20”. A lightweight detector flags messages that pair a time or day with a place or activity, locale-aware date rules and AI extraction fill in the details, and the result is a suggestion card with the source sentence highlighted, added with one tap. A missing day, time or place stays blank for you to complete, never guessed. Your own sent mail is scanned the same way, and without an AI model the rule-based detector still handles the common Italian and English patterns. Italian `03/04` reads as 3 April, relative dates resolve against the message date, and your own time zone applies unless the text names another.

A per-sender and per-account switch promotes any source to auto-add. Duplicate detection by UID and content hash stops a reply in the same thread from creating a second event.

## Security, spam, trust and multi-user

The server holds every user’s mail and tokens behind a public reverse proxy, so the login surface and the isolation between users carry most of the security work.

**Trust score**

Each message gets a badge (Trusted, Normal, Caution, Suspicious) with the reasons one tap away.

- Authentication: SPF, DKIM and DMARC results read from the receiving provider’s Authentication-Results header, plus our own DKIM and ARC re-check on the stored raw message.
- Impersonation: look-alike domains, a known contact’s display name on a new address, Reply-To that differs from From.
- Context: first-time sender, links whose text and target differ, shortened or IP-based links, risky attachment types and double extensions, BIMI and the TLS hops listed in Received headers.
- PTR and SPF are not re-run by us. Gmail and Outlook already checked them when the message arrived, and a client cannot see the original connecting IP reliably.

**Spam**

- Provider verdicts are respected: Gmail’s Spam label and IMAP Junk folders.
- Accounts without a provider filter use a local Bayesian classifier trained by your “report spam” and “not spam” actions, with an optional Rspamd sidecar. Reports are written back to the provider.
- Allow lists, block lists and exclusions work per sender, domain or mailing list. Nothing is ever deleted automatically; suspect mail moves to Spam.

**Certificates and signatures**

- IMAP and SMTP connections verify TLS certificates. Home servers with self-signed certificates use trust on first use, showing the fingerprint for approval.
- S/MIME and OpenPGP signatures on received mail are verified. Private keys never live on the server.

**Users and login**

- Roles: admin and user. Admins manage users, providers, quotas and server settings but cannot read mail through the app.
- Login: passkeys (WebAuthn) first, password with TOTP as fallback, and OIDC single sign-on for Authentik, Keycloak, Authelia or Google.
- Each device has its own revocable session or token. Rate limiting and lockout apply to every login path.
- Isolation: PostgreSQL row-level security plus per-user data keys. An audit log records logins, token use, admin actions and every agent action.

**Hardening**

- OAuth tokens and passwords are encrypted and never logged. Mail HTML is sanitised and shown in a sandbox under a strict content security policy.
- The image proxy and webhooks block private and internal addresses to prevent server-side request forgery.
- Containers run as non-root with a read-only filesystem. Releases ship with dependency audits and a software bill of materials.
- A trusted-proxy list sets which headers carry the real client IP. The docs warn that Cloudflare Tunnel decrypts traffic and limits upload size.

## Clients, theming, push and outage handling

One Flutter codebase produces the Android app, the Windows app and the web app, which the server serves itself and which also hosts the admin and configuration screens.

**Clients**

- Live updates arrive over a persistent connection (WebSocket or server-sent events) and catch-up uses a change cursor, so a client that was offline fetches only what changed.
- Each client keeps a local cache of recent mail, drafts and an outbox. Reading works offline, and queued actions replay when the server returns, with the server winning on message state.
- HTML mail renders in a WebView on Android and Windows and a sandboxed frame on the web.
- Linux and macOS builds follow later from the same code.

**Push**

- UnifiedPush (ntfy or another distributor) is the default on Android, with FCM as the fallback for stock phones. The web app uses Web Push.
- Every push is a content-free wake-up. The app then fetches the details from your server over TLS.

**Theming**

- Material 3 Expressive throughout, with a theme editor for seed colour and scheme variants, shapes, density, typography and uploaded fonts.
- Custom backgrounds with blur and opacity, and window transparency where the platform allows it: Mica or Acrylic on Windows, backdrop blur on the web.
- Automatic contrast checks stop a background from making text unreadable. Themes export and import as shareable packs: a short text with the colours and corners, or a file that also holds the picture and the font.
- Themes and settings are stored on the server per user and sync to every client. Each device can override them, including a “use system colour” choice for Android’s wallpaper-based dynamic colour.

**Outage handling**

- Planned stop or reboot: the server pushes “going down”, clients show a banner and queue actions. On start it pushes “back online, syncing N accounts” and each account resumes from its saved cursor (Gmail history ID, Graph delta token, IMAP UID and MODSEQ).
- Crash or power loss: clients miss the heartbeat and raise a local “server unreachable” notice, cleared on recovery. An optional external watchdog (Uptime Kuma, healthchecks.io or ntfy) sends its own alert.
- No mail is lost while the server is down, because it stays at the provider. After an outage the push says “N new messages” once instead of one alert per message. Rules run on catch-up, and scheduled sends follow the overdue policy.

## Fault matrix

Every fault below has a defined behaviour before any code is written; the design test for a feature is that its row in this table is filled in.

| Fault | What the system does |
| --- | --- |
| Planned reboot or update | Pushes “going down”, clients queue actions; on start pushes “back online” and each account resumes from its saved cursor |
| Crash or power loss | Clients miss the heartbeat and show “server unreachable”; optional external watchdog alerts; catch-up on return |
| OAuth token expired or revoked (Google app in Testing, password change, Microsoft conditional access) | Account flips to “needs re-authentication”, push alert, cached mail stays readable, outgoing mail queues |
| Provider rate limit or throttling (Gmail quota, Graph 429, IMAP bandwidth caps) | Exponential backoff with jitter, per-account budgets, import slows down and resumes |
| Provider outage | Account marked degraded, other accounts unaffected, retry with backoff |
| IMAP UIDVALIDITY change | Folder is re-synced and matched back to stored messages by Message-ID, so labels and threads survive |
| Same message in several folders or labels | One stored message, many memberships; no duplicates in the unified inbox |
| Message deleted at the provider | Removed from views on the next sync; the provider stays authoritative |
| Push service down (FCM, UnifiedPush distributor) | Clients fall back to the persistent connection while open and to periodic polling in the background |
| Phone or PC offline | Reading done: the app starts and shows the newest inbox conversations and anything opened before. Changes to conversations queue and are sent later, leaving mail that arrived since alone. Drafts and sent messages wait on the device; the server knows a message by its id, so it goes out once. Not offline: search beyond what was opened, and adding files |
| Two devices edit one draft | Version check; the later save wins and the other copy is kept as a conflict draft |
| Scheduled send missed during an outage | Done: up to an hour late it is sent at once, beyond that it is held and the user is asked |
| Rule or forward loop | Loop detection by hop count and message fingerprint; forwarding rules are off by default |
| AI model unreachable | Rules, search and sync keep working; AI jobs queue and retry; the UI shows which features are degraded |
| Malformed or hostile MIME and HTML | Tolerant parser stores the raw message untouched; the view falls back to sanitised text |
| Prompt injection in an email | Content is fenced as untrusted, dangerous tools need your approval, every action is audited |
| Disk filling up | Done: admins are warned at a threshold, then no new mail is fetched and nothing is indexed until there is room (other programs can still fill the disk) |
| Database or blob loss | Restore from backup; a mail file that is missing or damaged is fetched again when the message is opened; mail re-syncs from providers; overlay labels, rules, contacts and settings come only from the backup |
| Master key lost | Stored tokens are unrecoverable; every account needs re-authentication and a re-sync, so the key backup is part of setup |
| Failed upgrade or migration | Automatic backup before each migration; versioned migrations; documented rollback |
| Clock skew | Done: the clock is compared with a time server and admins are warned, since OAuth, TOTP and DKIM validity depend on it |
| Reverse proxy misconfiguration | Trusted-proxy list decides which headers to believe; startup warns when none is set |
| Large attachment through a proxy with a body-size limit | Done: the app sends large requests in pieces under 1 MB, trying a lost piece again; an error says so if a proxy refuses even those |

## Build versus reuse

The coding agent prefers a maintained library over custom code, but adopts one only after a short test shows it works. This is a preference, not a ban on writing code.

- **Reuse by default** for commodity and security-critical work: MIME parsing and building, DKIM, SPF and ARC checks, HTML sanitising, ICS parsing, OAuth, WebAuthn, cryptography, date parsing and database migrations.
- **Short test first.** Before adopting a library, the agent runs a brief trial against real input, such as a corpus of real mail or a Dovecot test server, and keeps the library only if it holds up. If it fails, the agent writes its own code for that part or wraps a weaker library behind a trait so it can be swapped.
- **Likely weak spots:** the Rust IMAP crates and Flutter HTML-mail rendering packages. Both sit behind an interface of our own.
- **Own code where it is the product:** cross-account threading, the sync state machine, the rule engine, the trust score, theming and body-event detection.
- **Checks for every dependency:** a licence compatible with AGPL-3.0, recent releases and more than one maintainer, `cargo audit` or `cargo deny` in CI, and an entry in the software bill of materials.

## Phased roadmap

Five phases, each ending at a gate that must pass before the next begins; the order is a proposal and the dates are left open.

*Diagram: Public beta ships at the end of Phase 2; intelligence follows (roadmap · 5 phases, 5 gates)*

The public beta gate is the first point where the apps can replace your current mail clients; AI, agents and calendar parsing build on that base.

## Risks, open questions and pushback

The biggest risk is scope: the full feature list is several years of work for one person, so the roadmap ships a usable mail client first and treats AI, agents and rich theming as later layers.

| Risk | Why it matters | Mitigation |
| --- | --- | --- |
| Scope | Gmail, Thunderbird and an AI agent in one project | Phased roadmap; every phase leaves a working product |
| Rust IMAP maturity | The IMAP crates have fewer years of edge cases than Go or Node libraries | Prefer the Gmail API and Graph for Tier 1; test IMAP against Dovecot, Stalwart and GreenMail; budget extra time |
| Google restricted scopes | A public Google app needs a paid security assessment | Each admin registers their own app; unverified production apps work for small private use with a warning screen |
| Flutter HTML-email rendering | Email HTML needs a real browser engine on each platform | WebView and sandboxed frame, tested on a corpus of real newsletters early |
| Material 3 Expressive gaps in Flutter | Compose gets Expressive first | Check current Flutter support before Phase 2 and build missing components once, in a shared package |
| Server compromise | One server holds all mail and tokens, and the master key sits beside it | Isolation, audit log, optional Vault or KMS for the key; document the trade-off plainly |
| Agent abuse | Mail content can steer an agent | Approval for every dangerous action, scoped tokens, audit log |
| Calendar mis-parsing | A wrong date silently ruins a calendar | Free-text events are suggestions; only deterministic sources auto-add |
| Proton Bridge fragility | Login can need manual 2FA and CAPTCHA | Tier 2, clearly labelled, optional sidecar |

**Existing alternatives.** Close projects already exist, so the gap is narrower than first assumed. [plMail](https://raw.githubusercontent.com/karatektus/pl_mail/main/README.md) is a self-hosted mail client with Android and iOS apps that connect to your own server, and it documents connecting Gmail and Outlook. [Kurrier](https://github.com/kurrier-org/kurrier) is a self-hosted workspace for email, calendars and contacts. [Mail-0 (Zero)](https://github.com/Mail-0/Mail-0) is an open-source Gmail alternative that can be self-hosted or connected to third-party providers, and [meremail](https://github.com/jcgurango/meremail) is a self-hosted client with a rules engine and a mobile PWA. Roundcube, SnappyMail, Nextcloud Mail, Cypht, Thunderbird and Mailspring are older options, named from memory. I did not check whether any of them offers the Rust core, Material 3 Expressive Flutter apps, MCP agent access, cross-account threading or body-parsed calendar events. Review plMail and Kurrier in detail before Phase 1: contributing to one of them is a real alternative to starting fresh.

**Decided since the first draft**

- Repository layout: left to the coding agent.
- Accounts: personal accounts first, Workspace and Microsoft 365 best-effort.
- Hardware: CPU-only server; AI generation through cloud providers or a remote Ollama.
- Backup: designed in the storage section, covering only the data that cannot be rebuilt.
- iOS: the web app as a PWA.
- Project name: Mailmux (mux = multiplexer: many mailboxes merged into one). Availability on GitHub, crates.io and the Play Store is unchecked; verify it before the first release.
