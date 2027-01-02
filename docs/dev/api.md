---
title: 'HTTP API'
description: 'The HTTP API of a Mailmux server: sign-in, messages, search, rules, events and administration.'
---

# Mailmux HTTP API (v1)

Base path: `/api/v1`. JSON in and out. Authenticated endpoints take
`Authorization: Bearer <token>`; the SSE endpoint also accepts `?access_token=<token>`
because EventSource cannot set headers.

Errors: non-2xx with body `{"error": "<message>"}`. Notable cases:
- `401` not logged in / bad credentials; `403` not allowed; `404` missing
- `400 {"error":"totp_required"}` on login when the account has TOTP and no code was sent
- `409 {"error":"untrusted_certificate:<imap|smtp>:<sha256 hex>"}` when adding or reconnecting an
  IMAP account whose IMAP or SMTP server presents a certificate that is neither CA-signed nor
  pinned: show the fingerprint, and on approval resend with `pinned_fingerprint` (IMAP) or
  `smtp.pinned_fingerprint` (SMTP) set. A certificate that changes later puts the account in
  `needs_reauth` with the fingerprint in `status_detail`.
- `429` too many login attempts; `502` provider rejected (wrong IMAP password etc.)
- `507` the server's disk, or the database's, is full

Times are RFC 3339 UTC strings. Ids are UUID strings.

## Setup and auth

| Method | Path | Body | Response |
| --- | --- | --- | --- |
| GET | `/setup` | | `{"needs_setup": bool, "passkeys": bool, "sso": string|null, "app_login": bool}` (`passkeys`: the server can take them; `sso`: the name of the provider users can sign in through; `app_login`: `/auth/app` is there; see below) |
| POST | `/setup` | `{"email","password","display_name"}` (first admin; password ≥ 12 chars) | `Me` |
| POST | `/auth/login` | `{"email","password","totp"?,"device_name"}` | `{"token","expires_at","user": Me}` |
| POST | `/auth/logout` | | `{"ok":true}` |
| GET | `/auth/me` | | `Me` |
| GET | `/version` | | `{"version"}` of the server |
| GET | `/auth/sessions` | | `[{"id","device_name","created_at","last_seen","current"}]` |
| DELETE | `/auth/sessions` | | signs out every other device: `{"revoked": n}` |
| DELETE | `/auth/sessions/{id}` | | `{"ok":true}` |
| GET | `/activity` | `kind`: `security` (sign-ins, passwords, accounts) or `assistants`; everything by default. `before`: the `id` of the last entry of the page before | the user's own audit log, newest first, 50 at a time: `[{"id","at","action","agent"\|null,"account"\|null,"detail","ip"\|null}]`. Failed logins with the user's address are in it. Entries are kept for a year |
| POST | `/auth/passkeys/login` | | `Challenge` |
| POST | `/auth/passkeys/login/confirm` | `{"id","credential","device_name"}` | as `/auth/login`; no password or second factor, the device has checked its owner. 401 when it does not hold |
| GET | `/auth/passkeys` | | `[{"id","name","created_at","last_used_at"}]` |
| POST | `/auth/passkeys` | `{"password","code"?}` (`code` when two-factor login is on) | `Challenge` to add one |
| POST | `/auth/passkeys/confirm` | `{"id","name","credential"}` | the new passkey; 400 `passkey_refused`, 409 when already registered |
| DELETE | `/auth/passkeys/{id}` | | `{"ok":true}` |
| POST | `/auth/app` | `{"challenge","device_name"}` | `{"code"}`, good once and for a minute: lets an app in as this user |
| POST | `/auth/app/finish` | `{"code","verifier"}` | as `/auth/login`; 401 when the code does not hold |
| GET | `/auth/sso` | | `{"name"\|null,"link":{"name","created_at","last_used_at"}\|null}`: the provider, and the user's account there |
| POST | `/auth/sso/login` | | `{"url","key"}`; 400 `sso_unreachable` |
| POST | `/auth/sso/login/finish` | `{"state","code","key","device_name"}` | as `/auth/login`; no second factor, that is up to the provider. 400 `sso_unlinked` when no user has linked that account, else `sso_failed` |
| POST | `/auth/sso/link` | `{"password","code"?}` | `{"url","key"}`, to link an account (replaces the earlier one) |
| POST | `/auth/sso/link/finish` | `{"state","code","key"}` | `{"ok":true}`; 409 `sso_taken` when another user has it |
| DELETE | `/auth/sso/link` | | `{"ok":true}` |
| GET | `/admin/sso` | (admin) | `{"configured","name","issuer","client_id","redirect_uri"}` |
| PUT | `/admin/sso` | (admin) `{"name","issuer","client_id","client_secret"?}` | `{"ok":true}`; asks the provider first, 400 `sso_provider: ...` when that fails. Without a secret the stored one stays |
| DELETE | `/admin/sso` | (admin) | `{"ok":true}` |
| POST | `/auth/totp` | | `{"secret","otpauth_uri"}` (enrolment; show QR of `otpauth_uri`) |
| POST | `/auth/totp/confirm` | `{"secret","code","password"}` | `{"recovery_codes":[10 × "xxxxx-xxxxx"]}`; signs out every other session |
| POST | `/auth/password` | `{"current_password","new_password","code"?}` | `{"ok":true}`; `code` needed with two-factor login; signs out every other session |
| POST | `/auth/totp/disable` | `{"password","code"}` | `{"ok":true}` |
| POST | `/auth/totp/recovery-codes` | `{"password","code"}` | `{"recovery_codes":[...]}` (old codes stop working) |
| POST | `/admin/users/{id}/password` | `{"new_password"}` | `{"ok":true}` (admin; temporary password, signs the user out everywhere) |
| POST | `/admin/users/{id}/totp/reset` | | `{"ok":true}` (admin; signs the user out everywhere) |
| GET | `/admin/users` | (admin) | `[Me]` |
| DELETE | `/admin/users/{id}` | (admin) `{"password"}`: the admin's own | `{"ok":true,"done"}`. Removes the user and all their data, not the mail at their providers. `done` false: a large mailbox is still being deleted. 409 `own_user`: nobody removes themselves |
| GET | `/admin/backups` | (admin) | `{"interval_hours","keep","dir","backups":[{"name","size","created_at"}],"copy":null\|{"kind","url","username","region","last_ok","error"}}` (newest first; `interval_hours` 0 means scheduled backups are off) |
| POST | `/admin/backups` | (admin) | `{"name","size","created_at"}` (takes a backup now) |
| PUT | `/admin/backups/copy` | (admin) `{"kind":"webdav"\|"s3","url","username","secret","region"}`: copy each backup there. Tried first: 400 `copy_url`, `copy_auth`, `copy_unreachable`, `copy_not_found` or `copy_refused: <status>`. An empty `secret` keeps the stored one for the same place | `{"ok":true}` |
| GET | `/admin/update` | (admin) | `{"current","latest":null\|{"version","url","notes","published_at"},"checked_at","check_failed","check_daily","install":"button"\|"native"\|"docker"\|"other","last":null\|{"status":"running"\|"done"\|"failed"\|"rolled_back","step","from","to","at"},"previous"}` (`previous`: the version to go back to) |
| POST | `/admin/update/check` | (admin) asks GitHub now | as above |
| POST | `/admin/update` | (admin) `{"action":"update"\|"rollback"}`: only where `install` is `button`. The server restarts; ask `GET` until `last.status` is no longer `running`. 400 `update_by_hand`, `update_nothing`, `update_running` | as above |
| DELETE | `/admin/backups/copy` | (admin) stops copying; the copies stay | `{"ok":true}` |
| GET | `/admin/backups/{name}` | (admin) | the encrypted backup file |
| POST | `/admin/users` | (admin) `{"email","password","display_name","admin":bool}` | `Me` |

Passkeys (WebAuthn) need `public_url` to be an `https://` address with a domain name (`http://localhost` also works), and only work on that domain. `Challenge = {"id","options"}`: pass `options` to `navigator.credentials.create` or `.get` as `publicKey` (binary fields are base64url) and send the result back in the shape of its `toJSON()`. A challenge takes one answer, within five minutes.

An app signs in through the browser like this: it makes a random `verifier` and `state` and opens `<server>/#app?challenge=...&state=...&to=...&device=...`, where `challenge` is the base64url SHA-256 of the verifier (PKCE, S256) and `to` a port on 127.0.0.1 where it listens, or `app`. The user signs in there and lets the app in; the browser goes to `http://127.0.0.1:<to>/?code=...&state=...`, or to `io.github.lucacraft89.mailmux://signed-in?code=...&state=...`. The code leads nowhere but to the same device.

Single sign-on (OpenID Connect) needs `public_url`. Open `url` in the browser and keep `key` there; the provider sends the browser back to `<public_url>/#sso?state=...&code=...` (`code` is empty when it refused), and `finish` takes those with the `key`, once, within 15 minutes. Users link their account while signed in: accounts are not matched by e-mail address nor created.

`Me = {"id","email","display_name","role":"admin"|"user","totp_enabled":bool,"recovery_codes_left":int,"track_opens":bool (messages can be sent with `track_opens`)}`

Two-factor codes: wherever a `code` (or login's `totp`) is taken, six digits are an
authenticator code and anything else is tried as a recovery code (case, dashes and
spaces ignored). Each authenticator time step and each recovery code works once.
Changes to two-factor settings answer a wrong password with `400 wrong_password` and a
wrong code with `400 wrong_code` (not 401, so clients do not treat it as a dead session).

## Accounts

| Method | Path | Body | Response |
| --- | --- | --- | --- |
| GET | `/accounts` | | `[Account]` |
| POST | `/accounts` | `{"provider":"imap"\|"pop3"\|"jmap"\|"ews","email","display_name","config": ImapConfig\|Pop3Config\|JmapConfig\|EwsConfig}` | `Account` |
| DELETE | `/accounts/{id}` | | `{"ok":true}` |
| GET | `/accounts/{id}/config` | | stored `ImapConfig` without credentials (`auth` keeps only `method`) |
| PUT | `/accounts/{id}/config` | `ImapConfig` (reconnect). An empty or missing password keeps the stored one while `host` and `smtp.host` are unchanged, else `400 password_required` | `{"ok":true}` |
| POST | `/accounts/{id}/sync` | | `{"ok":true}` |
| POST | `/sync` | `{"accounts":[id]?}`, null for all | Looks for new mail and waits up to 8 s: `{"accounts":[{"account_id","state"}]}` with `done`, `busy` (goes on), `importing` (the first import; new mail comes in between), `failed`, `needs_reauth` or `off` |
| GET | `/follow-ups` | — | `[{"id","subject","recipients":[string],"sent_at","due","raised","message_id"|null,"thread_id"|null}]`: messages sent with `remind_days`, oldest first. `raised`: the time came and nobody had answered (automatic replies do not count); such a one is left out once its conversation has anything new |
| DELETE | `/follow-ups/{id}` | — | ok: no reminder, or done with it |
| GET | `/accounts/{id}/aliases` | — | `{"found":[address]}`: at most 20 that may belong to the account and are not listed yet: those Gmail ("Send mail as") or a JMAP server names, and those that mail in Sent came from and that got mail here too |
| PUT | `/accounts/{id}/aliases` | `{"aliases":[address or "Name <address>"]}`: all of them, at most 50 | the `Account` with its `aliases`: further addresses that reach its mailbox, and `alias_names`, the names to send with, by address. Those Gmail or a JMAP server names are added on their own, once. Mail from them is the user's own, and `from` can name one when sending; the provider has to allow it. 400 `alias_taken`: an address of another account |
| POST | `/accounts/{id}/export` | `{"mailbox_id"?}`: one folder, or all mail of the account | `{"ticket","messages"}` |
| GET | `/export/{ticket}` | without a session, for 5 minutes | the mail as an mbox file (mboxrd). Read and starred are in `Status` and `X-Status`, the folders in `X-Gmail-Labels`. Messages whose file is lost are listed in a last message. 429 while three exports are being written |
| POST | `/accounts/{id}/import?mailbox_id=…` | one message (up to 50 MB): an eml file, or a message of an mbox file with its `From ` line, whose `Status`, `X-Status`, `X-Mozilla-Status` and `X-Gmail-Labels` headers give its state | `{"result":"added"\|"present"\|"deleted"}`: filed in that folder at the provider, without sending it; there already, in any folder; or only marked as deleted (Thunderbird). It comes in with the next sync, without a notification, rules or an automatic reply. 400 `not_mail`, `import_unsupported` (POP3, Outlook) or `refused: …`; 429 while the same message is still being added. IMAP, Gmail, JMAP and Exchange |
| PUT | `/accounts/{id}/spam-filter` | `{"enabled"}`: the filter that learns from the user's own mail; IMAP and POP3 only, off by default. `400 no_spam_folder` | `SpamFilter` |
| GET | `/spam-filter` | | `SpamFilter = {"spam","other","spam_needed","other_needed","ready"}`: examples in the user's mail now (mail in Spam; other mail that was read and kept). Nothing is moved before there are enough of both |
| GET | `/oauth/{idp}/status` | | `{"configured": bool}` (admin has set up that OAuth client) |
| POST | `/oauth/{idp}/start` | `{"redirect_after"?: string, "login_hint"?: email}` (reconnecting an account: the provider preselects it) | `{"auth_url"}`: open it in a browser |
| GET | `/oauth/{idp}/callback` | (the provider redirects here) | HTML page "account added, you can close this window" |
| GET | `/admin/oauth/{idp}` | (admin) | `{"client_id","configured","redirect_uri","tenant"?}` |
| PUT | `/admin/oauth/{idp}` | (admin) `{"client_id","client_secret","tenant"?}` | `{"ok":true}` |

`{idp}` is `google` (adds a `gmail` account) or `microsoft` (adds a `graph` account,
Outlook.com or Microsoft 365). `tenant` is Microsoft only: `common` (default),
`organizations`, `consumers`, a tenant id or a verified domain.

`Account = {"id","user_id","provider":"imap"|"gmail"|...,"email","display_name","status":"active"|"needs_reauth"|"degraded"|"disabled","status_detail","import_done","import_progress":{"done","total"},"last_sync_at","color"}`

`ImapConfig` (minimum): `{"host","port","security":"tls"|"starttls"|"plain","username","auth":{"method":"password","password"},"smtp":{"host","port","security"}}`.

`Pop3Config`: the same fields (the incoming server is POP3, usually port 995 with `tls`), plus `"delete_after_days"` (null, the default, leaves mail on the server; `0` deletes it right after download) and `"mirror_deletions"` (default true: mail deleted from the server by another client disappears here too). A POP3 account has Inbox, Sent, Archive, Spam and Trash; all but the Inbox exist only in Mailmux, moves change nothing on the server. Mail that has been in Trash for 30 days is deleted for good, on the server too.
Optional: `pinned_fingerprint`, `smtp.pinned_fingerprint`, `include_spam_trash`, `include_folders`, `exclude_folders`, `smtp_saves_sent`.
Typical: IMAP 993 `tls`, SMTP 465 `tls` or 587 `starttls`.

`JmapConfig`: `{"url","email","username","auth":{"method":"password","password"}}`. `url` is the
server's name, address (`/.well-known/jmap` is asked) or session address; only `https`, or `http` on
this machine. An empty `username` means that `password` is an API token (Fastmail), which needs access
to Email and Email submission. A self-signed certificate cannot be accepted. A message can be in several
mailboxes: archiving takes it out of the Inbox and leaves the others, moving takes it out of all.

`EwsConfig` (Exchange Server): the same fields. `url` is the server's name, the address of its web
mail, or that of EWS itself. `username` is `DOMAIN\name` or an address; empty means `email`. The server
says whether it wants NTLM or Basic.

## Mail

| Method | Path | Query/Body | Response |
| --- | --- | --- | --- |
| GET | `/mailboxes` | | `[{"id","account_id","remote_id","name","role","selectable"}]` |
| GET | `/threads` | `role` (`inbox`,`sent`,`drafts`,`trash`,`spam`,`archive`; omit for all), `account`, `address` (with `account`: only mail from or to this address of it), `group` (account group id), `mailbox_id` (one folder or label, from `/mailboxes`), `snoozed=true` (only snoozed conversations, in any folder; the inbox otherwise leaves them out), `starred=true` (only conversations with a starred message, in any folder but Trash and Spam), `unread=true` (only conversations with an unread message), `category` (`primary`, `updates`, `promotions`, `social`, `forums`: one inbox tab), `label` (a Mailmux label id: its conversations in any mailbox except Trash and Spam), `oldest=true` (oldest first), `before` + `before_id` (last_date and id of the last item, for paging in either order), `limit` (≤200, default 50) | `[ThreadSummary]` newest first, unless `oldest` |
| GET | `/threads/{id}` | | `[MessageRow]` oldest first |
| POST | `/threads/{id}/flags` | `{"seen"?: bool, "flagged"?: bool}` (seen: all messages; flagged: newest message, unflag: all) | `{"ok":true,"changed":n}` |
| GET | `/threads/ids` | the filters of `GET /threads` | `{"ids":[uuid],"more":bool,"account_ids":[uuid]}`: every conversation the list would show, up to 10,000 (`more`: there are others), and the accounts they are in. To act on all of them |
| POST | `/threads/flags` | `{"thread_ids":[...≤500],"seen"?,"flagged"?}`, as for one conversation | `{"changed":n,"threads":[those it changed]}` |
| POST | `/threads/mute` | `{"thread_ids":[...≤500],"muted":bool}`. Muting takes the conversations out of the inbox (as `archive`), ends a snooze, and from then on new mail in them is archived on arrival, after the rules, without a notification. It stays unread. Local only: other mail programs see the archiving, not the mute. `is:muted` finds them. Unmuting moves nothing | `{"changed":n,"archived":[thread ids that were in the inbox],"skipped":[...]}` |
| PUT | `/threads/{id}/note` | `{"note": string ≤10,000 characters}` | `{"note"}`. The user's own note on the conversation; an empty one removes it. Local only, in backups, and not open to assistants. Joined conversations show the notes of both, until one is written for the whole. `ThreadSummary` has its start as `note` when there is one, and the messages of `GET /threads/{id}` the whole as `thread_note` (empty without one) |
| POST | `/threads/merge` | `{"thread_ids":[...2 to 50]}`: join conversations into one. Later replies to either follow. Muted or snoozed only if all of them were. Local only, kept in backups | `{"thread_id","undo"}`; `undo` is the body for `/threads/arrange` |
| POST | `/threads/split` | `{"message_id"}`: make the message, with the replies to it, a conversation of its own | the same; 400 when the conversation starts with it |
| POST | `/threads/arrange` | the `undo` of either: takes it back | `{"thread_id":null,"undo"}` |
| POST | `/threads/snooze` | `{"thread_ids":[...≤1000],"until": RFC 3339 \| null}`. Local only (no provider has snooze): the inbox hides the conversations until `until` (at most ten years ahead), then they return at the top. `null` brings them back now, in their place | `{"changed":n}` |
| POST | `/threads/labels` | `{"thread_ids":[...≤1000],"label_id","add":bool}`. Puts a Mailmux label on every message of the conversations, or takes it off. Local only: no provider is told | `{"changed":n}` |
| POST | `/threads/tab` | `{"thread_ids":[…],"tab":"promotions"\|own tab id\|null,"senders":false}` | `{"senders":[address]}`. Shows conversations in another inbox tab; `null`: where they go by themselves. `senders`: all mail of who wrote in them too, stored and to come. Kept in Mailmux, Gmail's own tabs do not change |
| GET | `/tabs` | | `{"tabs":[{"id","name"}],"senders":[{"address","tab"}],"quiet":["promotions",…]}`: own inbox tabs, senders with a fixed one, and tabs whose mail does not notify (built-in words or ids). `category` in `/threads`, `/unread` and `ThreadSummary` is a built-in word or the id of an own tab |
| POST | `/tabs` | `{"name"}` | the tab; 409 if the name is taken. At most 20 |
| PATCH/DELETE | `/tabs/{id}` | `{"name"}` | the tab / `{"ok":true}`. Mail in a deleted tab goes back to the others |
| POST | `/tabs/senders` | `{"address","tab":…\|null}` | `{"ok":true}` |
| POST | `/tabs/quiet` | `{"tab","quiet":bool}` | `{"ok":true}`. Rules with `notify` still notify |
| GET | `/senders` | | `[SenderEntry]` |
| POST | `/senders` | `{"pattern","kind":"block"\|"allow","apply"?: bool (default true)}` | `{"entry":SenderEntry,"moved":n}`. Blocking sends the sender's new mail to Spam (no rule touches it) and, with `apply`, moves the newest 2000 already in the inbox; allowing takes their mail out of Spam, now and as it arrives. Nothing is deleted. An address entry wins over its domain's |
| DELETE | `/senders/{pattern}` | | `{"ok":true}` |
| GET | `/labels` | | `[Label]` by name |
| POST | `/labels` | `{"name","color"?}` | `Label` (409 if the name exists, ignoring case) |
| PATCH | `/labels/{id}` | `{"name"?,"color"?}` (`"color": null` clears it) | `Label` |
| DELETE | `/labels/{id}` | | `{"ok":true}` (comes off every conversation; the mail stays) |
| POST | `/accounts/{id}/folders` | `{"name","parent_id"?}` | the new mailbox. Made at the provider (IMAP, Gmail as a label, JMAP, Exchange, Outlook), in another folder with `parent_id`. 400 `folder_bad_name` (also a `/` or the server's own separator) or `folders_unsupported`; 409 `folder_exists` |
| PUT | `/mailboxes/{id}` | `{"name"}` | the mailbox, with the same `id`; it stays in the folder it is in. 400 `folder_fixed`: not a folder of the user's own (role `custom`) |
| DELETE | `/mailboxes/{id}` | | `{"ok":true}`. 409 `folder_not_empty` (mail or folders in it; a Gmail label can always go, its mail stays) or `folder_in_rule` |
| POST | `/mailboxes/empty` | `{"role":"trash"\|"spam","account"?,"address"?,"group"?}`: deletes for good all mail there, on the server too (Gmail accounts are skipped with a reason) | as `/threads/actions`, plus `"more":true` when the call must be repeated for the rest |
| POST | `/threads/actions` | `{"thread_ids":[...≤500],"op":"archive"\|"trash"\|"spam"\|"inbox"\|"move"\|"label"\|"unlabel"\|"destroy","mailbox_id"?}` | `{"changed":n,"skipped":[{"account_id","reason"}],"undo"?:[...]}`. `undo`, after `archive`, `trash`, `spam` and `move`, is for `/threads/restore` |
| POST | `/threads/restore` | `{"moves":[...≤2000 entries of undo]}`: puts each message back where it was | `{"changed":n,"left":[...]}`. `left`: the server still moves these to where the action sent them; send them again after a second |
| GET | `/messages/{id}` | `images=true` fetches remote images through the server and inlines them (public addresses only, tracking pixels skipped, 100 images, 5 MiB each, 20 MiB and 15 s in all). If the stored file is missing or damaged it is fetched from the provider again; 502 with `mail_file_missing` if that fails | `MessageBody` |
| GET | `/messages/{id}.{part}/mail` | `images` as above | `{"subject","from","to","cc","date","text","html"\|null,"attachments","remote_content_blocked","virus_scan"}`: a mail attached to the message, in that part. `/messages/{id}.{part}` also works before `/attachments/…` and `/viruses`, for the files in it, and goes on for mail within mail: `{id}.3.2`, at most 8 deep |
| POST | `/messages/{id}/signature/key` | `?accept=`: fingerprint of `enclosed`, to take that key for the sender's | `{"found":bool,"enclosed":string|null,"signature":Signature}`: looks up the OpenPGP key of the sender at their domain (Web Key Directory), then at keys.openpgp.org, keeps it and checks again. `enclosed`: no key found fits, but this one came with the message (a file, or its `Autocrypt` header) and made the signature. Only on the user's request: whoever publishes the key learns that the mail is read. 400 without an OpenPGP signature |
| GET | `/files` | `q` (as in `/search`: files of the messages it finds), `kind` (`image`, `pdf`, `document`, `sheet`, `slides`, `archive`, `media`, `other`), `account`, `address`, `group`, `limit` (50, at most 200); next page: `before`, `before_id`, `before_n` = `date`, `message_id`, `n` of the last one | `[{"message_id","thread_id","account_id","subject","from","date","n","part_index","filename","content_type","size","kind"}]`, newest first, without pictures inside the text, signatures and drafts. After an update older mail appears as the server gets to it |
| GET | `/storage` | `account` (optional: `largest` of this one only) | `{"accounts":[{"account_id","messages","bytes","folders":[{"mailbox_id","role","name","messages","bytes"}]}],"largest":[{"thread_id","subject","from","date","account_ids","messages","bytes"}]}`: sizes of the mail Mailmux knows. Folders and the 100 largest conversations come largest first; mail in Trash is left out of `largest`. A message in two folders counts in both |
| GET | `/accounts/{id}/quota` | | `{"quota":{"used","limit"}\|null}` in bytes, asked of the provider (IMAP `QUOTA`, JMAP quotas); null when it does not say or has no limit |
| GET | `/newsletters` | | `{"days":90,"newsletters":[{"account_id","address","name","messages","read","last_date","message_id","list_unsubscribe","unsubscribed_at"\|null,"accepted"}]}`: senders one can unsubscribe from, the most frequent of the last `days` days first, at most 200. Deleted mail counts; spam and suspicious mail do not. `message_id` is the latest message; `accepted`: the sender took the one-click request |
| POST | `/newsletters/started` | `{"account_id","address"}` | ok: the user goes on to unsubscribe in a mail or on a web page. One-click requests are noted by themselves |
| POST | `/messages/{id}/receipt` | `{"send":bool,"subject"?,"text"?}` | `{"ok":true}`: with `send` the read receipt (RFC 8098) went to `receipt_to`, otherwise none ever will. Only the first answer counts. 400 when the message asks for none, 502 when it could not be sent (ask again) |
| GET | `/messages/{id}/opens` | | `Opens`, or `null` when it was not sent with `track_opens` |
| GET | `/pictures/{token}.gif` | | no sign-in: the picture in a message sent with `track_opens`. The same for any token |
| POST | `/messages/{id}/unsubscribe` | | `{"ok":true}` once the sender accepted the one-click request (RFC 8058); 400 when `list_unsubscribe.one_click` is false or has no https address, 502 when the sender refused |
| POST | `/messages/{id}/invite/answer` | `{"answer":"accepted"\|"tentative"\|"declined","subject"?: string}` | `{"ok":true}` once an iTIP reply was mailed to the organizer from `invite.answer_from`; 400 when that is null |
| POST | `/messages/{id}/invite/calendar` | | `{"result":"added"\|"updated"\|"removed"\|"absent"\|"outdated"\|"managed"\|"unsupported","calendar":name,"moved_from":name\|null}`: brings the calendar in line with the message's event. That is the one the event is in already, else the one for the message's account, else the main one. With `?target=` (the `id` of a `Calendar`) and `&calendar=` (one of its `calendars`' `url`) it goes there, and moves out of the one it was in, which `moved_from` then names (by UID; a cancellation removes it; `absent`: it was not there; `unsupported`: Outlook cannot hold how it repeats; `managed`: Google or Outlook holds it from the invitation itself and keeps it up to date; `outdated`: the calendar has a later version, nothing changed). A changed occurrence leaves the rest of its series. The user's alarms stay, the sender's are dropped. 400 `no_calendar`, or a `caldav_*` code (`caldav_refused`: read-only) |
| POST | `/messages/{id}/bookings/{n}/calendar` | | the same for the nth of `bookings`, from 0; the later message about a booking wins |
| POST | `/messages/{id}/plans/{n}/calendar` | `{"title","start","end"?,"location"?}`: `start` and `end` both dates (the last day included) or both RFC 3339 times with an offset | the same for an event the user made out of the nth of `plans`; sending it again changes that event |
| GET | `/messages/{id}/raw` | | `message/rfc822` bytes |
| GET | `/messages/{id}/attachments/{part_index}` | `infected` | file download. 409 `virus found: …` if the server's scanner finds a virus, unless `infected=true` |
| GET | `/messages/{id}/attachments.zip` | `parts=2,3,5` | these files in one zip file; 409 as above, for the whole of it |
| GET | `/messages/{id}/attachments/{part_index}/text` | | `{"text"\|null,"cut":bool}`: the text of a PDF, Office, OpenDocument or text file, at most 200 kB (`cut` when there may be more); 400 for other kinds, 409 as above |
| GET | `/messages/{id}/attachments/{part_index}/thumbnail` | | a JPEG of at most 480 px a side of a PNG, JPEG, GIF or WebP picture, upright; 400 for other kinds, 409 as above |
| GET | `/messages/{id}/viruses` | | `{"files":[{"part_index","status":"clean"\|"infected"\|"unchecked","virus"?}]}`: what the scanner says about each attachment. `clean`: nothing known found; `unchecked`: the scanner is down or refuses the file. 404 on a server without one |
| POST | `/messages/{id}/flags` | `{"seen"?: bool, "flagged"?: bool}` | `{"ok":true}` |
| GET | `/unread` | | `{"total":n,"accounts":{account_id:n},"groups":{group_id:n},"addresses":{account_id:{address:n}},"categories":{"primary":n,...},"labels":{label_id:n}}`: unread inbox conversations (snoozed ones left out); `addresses` has the accounts with aliases; `labels` counts unread conversations per Mailmux label in any mailbox |
| GET | `/search` | `q` (Gmail syntax: `from:`, `to:`, `subject:`, `has:attachment`, `filename:`, `label:`, `in:`, `is:unread`, `before:`, `after:`, `larger:`, `account:`, `group:` (account group, exact name ignoring case), `category:` (inbox category; `personal` = `primary`), `"phrases"`, `OR`, `-`, `word*` (words that begin so); words are looked for in the subject, sender, body, file names and the text inside PDF, Word, Excel, PowerPoint, OpenDocument and plain text attachments, which are indexed in the background within a minute or so), `limit`, `before` + `before_id` (keyset cursor: `last_date` and `id` of the last thread shown, as for `/threads`), `meaning=true` (looks for what the plain words mean instead, best match first, one page of at most 50; everything else in `q` still filters; `502` if the model does not answer), `tz` (time zone in which the days of `before:` and `after:` begin: a name like `Europe/Rome` or an offset like `+02:00`; else the database's, normally UTC) | `{"threads":[ThreadSummary],"highlight":[string],"meaning":bool,"by_meaning"?:{"pending":int},"begins"?:true}` (`begins`: no mail has the words, so these have words that begin like them; `meaning`: the server can do this, see DEPLOY.md; `pending`: messages it has not read yet) |
| GET | `/search/ids` | `q`, `account`, `address`, `group` as in `/search` | as `/threads/ids`, for what a search by words finds |
| GET | `/account-groups` | | `[AccountGroup]`, in drawer order |
| POST | `/account-groups` | `{"name","account_ids":[uuid],"addresses":[{"account_id","address"}],"snoozed_until":timestamp|null}` | `AccountGroup`; `409 group_name_taken` (names are unique ignoring case), `400 invalid_group_name` (empty or over 64 characters) |
| PUT | `/account-groups/{id}` | `{"name","account_ids","addresses"?}` (`addresses` missing: as they are) | `AccountGroup` |
| PUT | `/account-groups/order` | `{"ids":[uuid]}` | `[AccountGroup]` in the new order |
| DELETE | `/account-groups/{id}` | | `{"ok":true}`; accounts and mail are untouched |
| GET | `/contacts` | `q` (prefix of an address or of any word of a name), `limit` (≤20, default 8) | `[{"email","name","sent_count","recv_count","last_at","saved","others"}]`, people the user wrote to or saved first; another address of someone (`others`, filled in the address book only) only when their main one does not match |
| GET | `/contacts/book` | `q` (part of an address or name, accents ignored), `saved` (`true`: only contacts the user added, edited or imported), `written` (`true`: only people the user wrote to, the most often first), `limit` (≤500, default 100), `offset` | `[Contact]`, saved and written-to first, then by name; a person with several addresses once, under the main one, with the others in `others` and all their mail in the counts |
| GET | `/contacts/duplicates` | | `[[Contact]]`: contacts with the same full name, the most used address first; only among those the user wrote to or saved |
| PUT | `/contacts/{email}` | `{"name","others"?,"saved"?}`; `saved: false` only brings a removed address back; `others`: every other address of the same person (≤30), those left out stand on their own again | the `Contact`, now saved; a non-empty name is kept against the names later mail uses, an empty one hands the name back to mail; brings a removed address back |
| GET | `/contacts/export` | `q`, `saved`, `written` as for the book | a vCard 3.0 file (`text/vcard`), one card for each person with all their addresses |
| POST | `/contacts/import` | `{"text"}` or `{"data"}` (the file in base64, when its charset is not known): a vCard file (2.1, 3.0 or 4.0: Google, Outlook, Apple, CardDAV exports; up to 32 MiB) | `{"imported","duplicates"}`; every EMAIL of every card is saved under the card's FN (or N) |
| DELETE | `/contacts/{email}` | | `{"ok":true}`; takes the address out of the address book and suggestions until the user writes to it |
| GET | `/away` | | null before it was ever set up, or the out-of-office reply: `{"enabled","starts","ends","subject","text","accounts":[id],"addresses":[{"account_id","address"}],"known_only","active","answered","answered_who":[address]}`; `active`: it answers right now; `answered`: how many got it since it was turned on, `answered_who`: the latest 100 |
| PUT | `/away` | `{"enabled","starts","ends","subject","text","accounts":[id],"addresses"? (single addresses of further accounts; missing: as they are),"known_only"?}` (`ends`: the first moment without it, within two years; to turn it on: a subject, a text, an account and an end to come) | the same as GET. Sends plain text, once to each person until it is turned on anew, about a minute after their mail came in, at most 200 a day. Only for mail that arrived meanwhile, reached the inbox and names the account or one of its `aliases` in To or Cc (the reply comes from that address); never to lists, automatic or bulk mail, blocked senders or senders with a warning (RFC 3834). `known_only`: only people the user has written to or saved. The original's subject follows `subject` |
| GET | `/calendars` | | `[Calendar]`, the main one first: `{"id","kind":"caldav"\|"google"\|"microsoft","url","username","calendars":[{"url","name"}],"calendar","accounts":[account ids],"addresses":[{"account_id","address"}],"auto","error"\|null}`, the accounts whose calendars events are added to (`calendar`: the chosen one's `url`; `accounts`: mail accounts whose events go here rather than to the main one; `addresses`: the same for single addresses, which win over their account; `auto`: events in new mail are added without being asked; `error`: why that last failed, one of the codes below) |
| GET | `/calendar` | | the main one, or null |
| PUT | `/calendar` | `{"url","username","password"}` (https only; the server's plain address is enough) | the `Calendar`, with every calendar the user can add events to. One more, unless that sign-in is there already; 400 `caldav_url`, `caldav_auth`, `caldav_unreachable`, `caldav_not_found` or `caldav_server` |
| POST | `/calendar/google` | `{"login_hint"?}` | `{"auth_url"}`: Google's consent page, to add a Google calendar account (the OAuth client of `/admin/oauth/google`) |
| POST | `/calendar/microsoft` | `{"login_hint"?}` | the same for an Outlook calendar (the OAuth client of `/admin/oauth/microsoft`) |
| POST | `/calendar/choose` | `{"id"?,"calendar"?,"auto"?: bool,"accounts"?: [account ids],"addresses"?: [{"account_id","address"}],"main"?: true}`; without `id` the main one | the `Calendar`. A mail account can be in the `accounts` of one only, and an address in the `addresses` of one. `auto` applies to mail that arrives from then on, from verified senders the user has written to or always allows; an invitation must come from its organizer. Declining one that was added this way takes it out again |
| DELETE | `/calendar?id=` | | `{"ok":true}`; events stay. Without `id` the main one |
| GET | `/carddav` | | `[CardDav]`: `{"id","url","username","error"?,"synced_at"?,"contacts","write_back"}`; `error` is one of `carddav_auth`, `carddav_unreachable`, `carddav_not_found`, `carddav_too_large`, `carddav_server`, `carddav_url`, `carddav_refused` (the user may not write there) |
| POST | `/carddav` | `{"url","username","password"}` (https only; the server's plain address is enough) | the `CardDav`, after its first sync or 12 s, whichever comes first; the same url and username again replaces the password; 400 with one of the codes above when the sign-in or discovery fails |
| PATCH | `/carddav/{id}` | `{"write_back"}`: also write to the server what changes here: new saved contacts (with a name), names the user chose, joined addresses. Cards are never deleted there; one deleted there is no longer saved here | the `CardDav` after syncing |
| POST | `/carddav/{id}/sync` | | the `CardDav` after syncing now |
| DELETE | `/carddav/{id}` | | `{"ok":true}`; contacts saved only because of it are no longer saved |
| GET | `/contact-groups` | | `[{"id","name","members":[addresses],"updated_at"}]`, by name |
| POST | `/contact-groups` | `{"name","members"?}` (≤1000 addresses, lowercased, repeats dropped) | the group; 409 when the name is taken (case ignored) |
| PATCH | `/contact-groups/{id}` | `{"name"?,"members"?}` (members replaces the list) | the group |
| DELETE | `/contact-groups/{id}` | | `{"ok":true}` |
| POST | `/send` | `SendRequest`, plus optionally `delay_secs` (≤120, "undo send") or `send_at` (RFC 3339, ≤1 year ahead) | `{"ok":true}`, or `{"ok":true,"outbox_id","send_at"}` when queued. With `client_id` (a UUID the client makes up for the message) it always goes through the outbox, and asking again with the same id, because no answer came, gives the first one's `outbox_id` and sends nothing. `replaces`: ids of earlier versions that got no answer; 409 `already_sent` if one of them had arrived |
| POST | `/uploads` | raw file bytes as the body (≤25 MB), `filename` query, `Content-Type` header | `Upload = {"id","filename","content_type","size","created_at"}` |
| any | any | `X-Body-Parts: id,id,…` and no body | The body is the contents of these uploads in order (≤50 MB in all), which are then deleted. The app sends bodies over 960 kB this way, to get through proxies with a limit |
| GET | `/uploads/{id}` | | the uploaded bytes (`attachment` disposition) |
| GET | `/outbox` | | `[{"id","account_id","to":[string],"subject","send_at","status":"pending"\|"sending"\|"failed","attempts","last_error"}]` |
| DELETE | `/outbox/{id}` | | the queued `SendRequest` (undo / edit); `409 already_sending` while it is being sent |
| POST | `/outbox/{id}/send` | | `{"ok":true}`; a pending or failed message goes now |
| GET | `/drafts` | `limit`, `asked=true` (only those an assistant asks to send) | `[Draft]`, newest first. One an assistant asks to send has `asked_by` (its name) and `new_recipients` (addresses the user has never written to); saving over it makes it an ordinary draft |
| POST | `/drafts` | `DraftSave` | `Draft` |
| GET | `/drafts/{id}` | | `Draft` |
| PUT | `/drafts/{id}` | `DraftSave` with `revision` (the one you edited) | `Draft`; 409 if another device saved since |
| DELETE | `/drafts/{id}` | | `{"ok":true}` |
| POST | `/messages/{id}/draft` | optional `{"again":true,"to"?:[address]}`: a message the user sent, as a new draft; with `to`, only to those | `Draft` made from a message in an account's Drafts, with its files and `draft_of`; the same one when asked again, unless the message is newer. 400 when the message is no draft, or with `again` not one the user sent. Formatted text comes as Markdown |
| POST | `/drafts/{id}/send` | optional `{"delay_secs"}` or `{"send_at"}` as for `/send`; `revision`: send only if the draft is still at it, else 409; `client_id` and `replaces` as for `/send` | as `/send`; the draft is deleted once sent or queued |
| GET | `/push/vapid-key` | | `{"public_key"}`: base64url, for `pushManager.subscribe({applicationServerKey})` |
| GET | `/push/subscriptions` | | `[{"id","kind","device_name","created_at","last_success_at","failures"}]` |
| POST | `/push/subscriptions` | `{"kind":"webpush"\|"unifiedpush","endpoint","keys":{"p256dh","auth"},"device_name"}` | subscription |
| DELETE | `/push/subscriptions/{id}` | | `{"ok":true}` |
| POST | `/push/unsubscribe` | `{"endpoint"}` | `{"ok":true}` |
| POST | `/push/app` | `{"device_name"}`: this sign-in gets its pushes from `/push/listen` | subscription, `kind` `app` |
| DELETE | `/push/app` | | `{"ok":true}` |
| GET | `/push/listen` | SSE, header `Last-Event-ID` | the pushes for this sign-in, see Push; 404 without `/push/app` |
| POST | `/push/test` | | `{"delivered","failed"}` |
| GET | `/push/mail` | | `[{"message_id","thread_id","account_id","account","from_addr","from_name","sender_verified","risky","subject","snippet","date","picture"}]`: what the last `new_mail` notifications are for, newest first, one per conversation, at most 20: only what is still unread and in the inbox. `picture` is the part of the first attached image, or null |
| GET | `/keys` | | `[{"fingerprint","addresses":[string],"public_key","made_at"|null}]`: the user's own OpenPGP keys, to open mail encrypted to them. `public_key` is the half for others, armoured |
| POST | `/keys` | `{"key","passphrase"}`: a private key, armoured | the key as above; 400 `key_passphrase`, `key_public_only`, `key_cannot_decrypt` or `key_unreadable`. It is kept without its passphrase, encrypted with the user's data key. At most 20 |
| POST | `/keys/new` | `{"address","name"}`, one of the user's addresses | a new key (Ed25519 and Curve25519) |
| POST | `/keys/people` | `{"addresses":[string]}` | `{"missing":[string]}`: those mail cannot be encrypted to. Keys not known yet are looked up |
| PUT | `/keys/people` | `{"address","key"}`: somebody else's public key, armoured | `{"fingerprint"}`; 400 `key_unreadable`, `key_other_address` or `key_cannot_encrypt`. From then on the one used for that address |
| POST | `/keys/{fingerprint}/export` | `{"passphrase"}`, at least 8 characters | `{"key"}`: the private key, armoured and locked with it |
| DELETE | `/keys/{fingerprint}` | | `{"ok":true}` |
| GET | `/push/quiet` | | `{"on","starts","ends","weekends","utc_offset"}` or null: quiet hours, see Push |
| PUT | `/push/quiet` | the same. `starts` and `ends`: minutes after midnight, over midnight if `ends` is smaller. `weekends`: all of Saturday and Sunday too. `utc_offset`: minutes ahead of UTC; the app sends it again when it changes | `{"ok":true}` |
| GET | `/push/accounts` | | `{"account_ids":[…],"addresses":[{"account_id","address"}]}`: accounts, and single addresses of others, whose mail does not notify. Mail that names another address too does |
| PUT | `/push/accounts` | the same; what is not the user's is left out. Rules with `notify` still notify | `{"ok":true}` |
| GET | `/changes` | `since` (seq), `limit` | `[{"seq","entity","entity_id","op"}]` |
| GET | `/events` | SSE | events below |

`AccountGroup = {"id","name","account_ids":[uuid],"addresses":[{"account_id","address"}]}`. `account_ids` are whole
accounts; `addresses` single ones of other accounts (the main one or an alias), with the messages from or to them. The
main address also has the messages that name none of the account's addresses, such as those from lists. What is not the
user's is dropped on save; accounts and aliases deleted later are left out when groups are read.
`GET /threads?group={id}` lists only messages in the group (404 for an unknown group).

`ThreadSummary = {"id","subject","last_date","snippet","participants":[string],"message_count","unread_count","flagged","has_attachments","account_ids":[uuid],"own":{"account_id","address"}|null (the user's address the latest message from someone else is for),"avatar_addr","avatar_name","avatar_verified","snoozed_until","muted","category","labels":[uuid],"trust","code"?,"files":[{"message_id","part_index","filename"|null,"content_type","size","kind"}],"file_count"}`. `files` are up to two attached files, those of the latest message first (`kind` as in `/files`), and `file_count` how many the conversation has; pictures within the text do not count. `code` is the one-time code in the latest message, for a day. `labels` are the Mailmux labels on any of its messages. `trust` is the worst trust badge (see `Trust`) among its messages from others, as worked out when each arrived; mail stored before badges existed is filled in in the background. `category` is the inbox tab of the latest message from someone else: Gmail's own tab where the message has one, else one worked out from the headers (List-Unsubscribe, List-Post, Precedence, Auto-Submitted, Microsoft's bulk level, sender names and well-known social networks). Mail stored before categories existed is classified in the background shortly after an upgrade and shows as `primary` until then.

`MessageRow = {"id","account_id","thread_id","message_id_hdr","subject","from_addr","from_name","to_addrs","cc_addrs","date","snippet","has_attachments","attachment_names","is_seen","is_flagged","is_answered","is_draft","mailboxes":["role:name"]}`

`Opens = {"sent_at","opened_at"|null,"last_opened_at"|null,"opened_by":"gmail"|"yahoo"|"other"|null,"opens":n (within ten minutes counts once),"auto_at"|null,"auto_by":"apple"|"gmail"|"scanner"|null (a program loaded the picture on its own)}`. `ThreadSummary.opens` is `opened`, `auto` or `no` for the latest such message, and missing when there is none; `MessageBody.opens` is `Opens` or null. `ThreadSummary.to` names the recipients of the latest message when the user wrote all of them; `avatar_addr` is then the first of them.

`MessageBody = MessageRow + {"text","html"|null,"attachments":[{"filename","content_type","size","content_id","is_inline","in_body" (the `html` shows this picture),"part_index"}],"list_unsubscribe":{"uris","one_click"}|null,"has_calendar","invite":Invite|null,"bookings":[Booking],"code"?:string (a one-time code to sign in or confirm with, for a day),"parcels":[Parcel],"plans":[Plan],"auto_calendar"|null,"spam_filtered","remote_content_blocked","encryption":Encryption|null,"certified":Certified|null,"details":Details,"virus_scan","receipt_to":string|null,"read_by":[{"reader","read_at"}],"bounce":Bounce|null}`. `receipt_to`: the address that asked for a read receipt, until `/messages/{id}/receipt` settles it. `read_by`: who confirmed to have read this message of the user. `virus_scan`: the server has a virus scanner, see `/messages/{id}/viruses`. `spam_filtered`: the user's own spam filter moved it to Spam. `html` is also null when it nests absurdly deep. `auto_calendar` names the calendar the events went to on their own.

`Details = {"from":Person|null,"reply_to":[Person],"to":[Person],"cc":[Person],"bcc":[Person],"mailed_by"|null,"signed_by"|null,"tls":bool|null}` with `Person = {"name"|null,"address"}`. `mailed_by` (SPF) and `signed_by` (DKIM) are domains the receiving server or Mailmux itself confirmed; `tls` says whether the message reached that server encrypted. Each is null when unknown.

`Booking = {"kind":"flight"|"train"|"bus"|"lodging"|"restaurant"|"car"|"event","title","start","end"|null,"all_day","location"|null,"reference"|null,"cancelled"}`: a ticket or reservation the sender describes with schema.org markup (JSON-LD or microdata) in the HTML. `start` and `end` are like in `Invite`; with an offset they are in the time of the place itself (a flight lands in the time of its destination). Empty when there is an `invite`.

`Parcel = {"carrier","number","url"}`: a tracking number in the text (its check digit is right) or in a link to a carrier, at most 5. `url` always leads to the carrier's own site.

`Plan = {"text","title"|null,"date"|null,"time"|null,"end"|null,"place"|null}`: a meeting the text of a personal message talks about, in English or Italian ("dinner at Marco's on Friday at 8"). `text` is the sentence that says so, `title` what for, `date` counts from the day it was sent, `time` and `end` (`18:30:00`) are as the clocks show it. A suggestion only: what the text leaves open, or can be read in two ways ("next Friday"), is null. Quoted text is skipped, and there are none next to an `invite` or `bookings`.

`Bounce = {"recipients":[{"address","delayed":bool (still tried),"reason":"address"|"domain"|"full"|"disabled"|"size"|"refused"|"unreachable"|"other","detail"|null (the server's words)}],"message":id|null (the sent message, if it is here)}`

`Invite = {"method":"request"|"cancel"|"reply"|"counter"|"publish","title","location","join":url|null (its video call, only at known services),"start","end","all_day","time_zone","repeats":"daily"|"weekly"|"monthly"|"yearly"|"other"|null,"organizer":Attendee|null,"attendees":[Attendee],"more","answer":"accepted"|"tentative"|"declined"|null,"answer_from":email|null,"occurrence":bool (one date of a series),"replaced":{"date"|null,"cancelled"}|null (a later mail of the same sender changed the event)}`, `Attendee = {"name","address","status":"accepted"|"declined"|"tentative"|"none"}`: the event in the message's calendar part. `start` and `end` are dates when `all_day` (`end` is the last day, null for a single one), else RFC 3339 times. They have no offset when the event names no time zone, or one the server cannot resolve, which is then in `time_zone`: show such a time as it is, never converted. `more` counts further events in the file. `answer` is what the user answered from Mailmux; `answer_from` is their address an answer would come from, null when there is nothing to answer (not a request, no organizer, or their own event).

`Trust = {"level":"suspicious"|"caution"|"normal"|"trusted","reasons":[{"code","detail"?,"weight"}]}`, on `MessageBody` as `trust`: an explainable badge worked out when the message is opened, from the receiving server's `Authentication-Results` (`dmarc_pass`, `dmarc_fail`, `auth_fail`) or Mailmux's own DKIM check (`dkim_verified`), the signature of a PEC provider (`certified`), impersonation (`your_name_other_address`, `name_address_mismatch`, `known_name_new_address`, `lookalike_domain`, `international_domain`, `reply_to_differs`), links (`link_text_mismatch`, `ip_link`, `shortened_link`; Microsoft Safe Links and Google redirects are unwrapped first), attachments (`risky_attachment`, `double_extension`) and the address book (`from_you`, `known_correspondent`, `first_time_sender`). `weight` is negative for warnings (-1 weak, -2 medium, -3 strong) and positive for reassurances. Any strong warning, or warnings adding up to 4, makes it `suspicious`; 2 or 3 make it `caution`; A `dmarc_pass` is only believed where the header is known to be the receiving server's: Gmail and Microsoft accounts, or an IMAP/POP3 server that stamps its own domain. Otherwise Mailmux verifies the DKIM signature itself when the message arrives (aligned with the From domain). `trusted` needs no warning and mail verified either way from someone the user has written to (or the user's own mail). The level is also stored when a message arrives, before rules run, so `trust:suspicious` (or `caution`, `normal`, `trusted`) works in search and rules.

`Signature = {"kind":"smime"|"openpgp","status","addresses":[string],"name"|null,"issuer"|null,"key"|null,"key_source":"domain"|"keyserver"|"user" (given or accepted by the user)|"earlier" (given before another)|"own"|null,"signed_at"|null}`, on `MessageBody` as `signature`, null when the message is not signed as a whole (a signed part inside something else does not count). Worked out when the message is opened, without asking anyone. `status`:

- `valid`: unchanged and signed for the From address; S/MIME by a certificate from an authority in Mozilla's list for email or in `MAILMUX_SMIME_CA_FILE`, OpenPGP by a key known for that address.
- `other_address`: unchanged, but signed for `addresses`. `unknown_signer`: no known authority issued the certificate.
- `expired`: outside the time the certificate or key was good for. `revoked`: the OpenPGP key was withdrawn. S/MIME certificates are not checked for revocation.
- `no_key`: the OpenPGP key is not known; `key` is its fingerprint or id.
- `changed`: the text or an attachment is not what was signed. `unsupported`: damaged, or made with SHA-1, MD5, short keys or rare methods.
- `encrypted`: the message could not be opened; for OpenPGP `encryption` says why. S/MIME encryption is never opened.

The subject and other headers are not covered. Text that travels inside an S/MIME signature (`application/pkcs7-mime`) is read like any other, and the signature itself is not listed as an attachment. Known OpenPGP keys are looked up again once a week.

`Certified = {"kind","part"|null,"note","verified","attachments"}`, on `MessageBody` as `certified`: Italian certified mail (PEC, RFC 6109).
`kind`: `message`; `ordinary` (mail from outside PEC); or a receipt: `accepted`, `not_accepted`, `delivered`, `not_delivered`, `late` (not yet
delivered), `taken_over`, `virus`. `verified`: the provider's S/MIME signature is valid; without it anybody may have written the headers.
`part`: the part with the message in the envelope. For `message`, `text` and `html` are those of that message, `attachments` here its files (at
`/messages/<id>.<part>/attachments/…`), and `note` is what the provider wrote around it. Receipts join the conversation of the message they
are about; certified mail never joins one by its subject.

`Encryption = {"status","subject"|null}`, on `MessageBody` as `encryption`, null when the message was not encrypted with OpenPGP as a whole (PGP/MIME, or a text that is nothing but a PGP message). `status`:

- `opened`: one of the user's own keys opened it. `text`, `html`, `attachments` and `signature` are those inside; `subject` is the real one, when only a stand-in such as `...` travels in the open. The answer then has `Cache-Control: no-store`: clients keep no copy.
- `no_key`: none of the user's keys is for it. `damaged`: changed on the way or not complete. `unprotected`: encrypted in the old way that does not show changes.

Only `/messages/{id}`, its attachments and forwarding open messages. Search, rules, AI features, assistants and exports see them as they came.
`html` is already sanitised server-side (no scripts, no remote images); still render it in a sandboxed view
with JavaScript disabled. Inline images referenced as `cid:` are replaced by `data:` URIs (raster types only; at most 5 MB each, 15 MB per message).

`SendRequest = {"ask_receipt"?: bool (asks the recipients for a read receipt),"track_opens"?: bool (puts a picture in that shows when it is opened; 400 with `encrypt`, or when `Me.track_opens` is false),"draft_of"?: uuid (a message in the account's Drafts this goes on with: to Trash once sent),"encrypt"?: bool (with OpenPGP, to the keys of all recipients, and signed; 400 `pgp_no_key: addresses`, `pgp_own_key` when the user has no key, or `encrypted_too_large`),"remind_days"?: 1–365 (comes up under /follow-ups if nobody has answered this many days after it was sent),"account_id","from"?: one of the account's aliases,"to":[string],"cc":[string],"bcc":[string],"subject","text","html"?,"in_reply_to_message"?: uuid,"attachments"?:[AttachmentRef],"format"?,"source"?}` (each address `a@b.c` or `Name <a@b.c>`)
(`in_reply_to_message` sets In-Reply-To/References from that stored message.)

`AttachmentRef = {"upload_id","filename","content_type","size","inline"}`. Files come from `POST /uploads`
(25 MB in total per message). An `inline` file is placed in a `multipart/related` part next to the HTML with
Content-ID `<{upload_id}@mailmux>`, so the HTML refers to it as `cid:{upload_id}@mailmux`; without HTML,
inline files are sent as ordinary attachments. The message is `multipart/mixed[alternative[text, related[html, inline…]], files…]`,
with parts left out when empty.

`format` (`"markdown"`, `"html"` or `"plain"`) and `source` (what the user typed) are not sent; the client
renders `text`/`html` itself. They are kept so that a queued message or a draft reopens in the editor as written.
An upload that no draft or queued message refers to is deleted 7 days after it was made (sent mail keeps its own copy).

### SSE events (`/events`)
Each `data:` line is JSON with a `type`:
- `{"type":"changed","seq_hint":null}`: something changed; refetch the current list or call `/changes`
- `{"type":"account_status","account_id","status"}`
- `{"type":"import_progress","account_id","done","total"}`
- `{"type":"disk","level","free_mb"}`: space on the server's disk, sent on connecting and when it changes. `full`: no new mail is fetched until there is room; `low`: a warning, which only admins get (others see `ok`, and never `free_mb`)
- `{"type":"backup","failing","copy_failing"}`: admins only, sent on connecting and when it changes: backups cannot be written; copies have failed for a day
- `{"type":"update","version"}`: admins only, sent on connecting and when it changes: a newer version of the server, null when there is none
- `{"type":"apps","version","url","files":[{"name","url"}]}`: the newest Android, Linux and Windows apps, sent on connecting once the server has looked. Never with `MAILMUX_UPDATE_CHECK=off`
- `{"type":"clock","ahead_secs"}`: admins only, sent on connecting and when it changes: how far the server's clock is ahead (behind: negative), 0 when it is right
- `{"type":"notice","notice"}`: `notice` is what a [push message](#push) says, sent at the same moment to every connected client. The Linux and Windows apps notify from it; clients with a push subscription ignore it
- `{"type":"server_going_down"}`: show a banner; queue actions until `/readyz` answers again

## Health
`GET /healthz` → `ok`; `GET /readyz` → `{"database":"ok"}` or 503.

## Drafts

`Draft = {"id","account_id"|null,"from"?,"remind_days"?,"ask_receipt"?,"track_opens"?,"draft_of"?,"encrypt"?,"revision","created_at","updated_at","to":[],"cc":[],"bcc":[],"subject","text","html"|null,"in_reply_to_message"|null,"attachments":[AttachmentRef],"format"|null,"source"|null}`.
`DraftSave` is the same without `id` and timestamps (`revision` only on update). Content is
encrypted with the user's key. Drafts are kept by Mailmux and synced across its clients;
they are not yet copied to the provider's Drafts folder.

## Preferences and theme

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/prefs` | | `{"revision","doc"}`: settings of the interface, shared by the user's clients (at most 64 kB). `texts.{id}` is `{"name","text"}`, a text to insert when writing, in Markdown. `signatures.{account id}` is `{"text","reply"?}` in Markdown, added by the client that writes the message: `reply` is the one for replies and forwards (empty for none, missing for the same one). `time_zone`: where the user is, a name like `Europe/Rome` or an offset like `+02:00`, which the apps keep up to date; days in rules and in assistants' searches begin there |
| PATCH | `/prefs` | a JSON merge patch: `null` removes a key | the same after the change; other clients get a `prefs_changed` event |
| PUT | `/theme/{kind}` | the file itself. `background`: JPEG, PNG, GIF or WebP, at most 25 MB, kept as a JPEG of at most 2560 px without camera details. `font`: TrueType or OpenType, at most 8 MB | `{"hash"}`, which the theme in `/prefs` (`appearance.background`, `appearance.font`) then names. The newest 4 of each kind are kept |
| GET | `/theme/{kind}/{hash}` | | the file; 404 if it is not kept any more |
| DELETE | `/theme/{kind}/{hash}` | | `{"ok":true}` |

## Push

Web Push (RFC 8030, RFC 8291 `aes128gcm`, RFC 8292 VAPID), for browsers and for
UnifiedPush distributors on Android. Payloads are content-free wake-ups:
`{"type":"new_mail","count"}` (coalesced over a few seconds; only for mail that arrives
after an account's first import), `{"type":"no_answer","count"}` (messages sent with `remind_days` had no answer), `{"type":"snooze_ended","count"}` (snoozed
conversations came back), `{"type":"account_needs_reauth","account_id"}`,
`{"type":"approval_needed"}` (an assistant asks to send a message or to delete mail),
`{"type":"digest_ready"}` (the daily overview of new mail is there),
`{"type":"not_sent"}` (a queued message was marked `failed`),
`{"type":"disk_space","full"}` (to admins: the server's disk is running out, or did),
`{"type":"new_login"}` (someone signed in to the user's account),
`{"type":"test"}`. Endpoints must be https (http only for localhost). A subscription the
push service reports gone (404/410) is removed; one that fails 10 times in a row is dropped.

An app can do without a push service: after `POST /push/app` it keeps `GET /push/listen` open.
Each event is a payload as above, with an `id`. The server keeps them for a day, at most 50, until
the app connects again with the last one it handled as `Last-Event-ID`; what came after that is
sent again. A comment comes every 50 seconds. The connection ends when the device is signed out.

An app that wants to say more than how many there are asks `/push/mail` when `new_mail` comes.

During quiet hours `new_mail`, `no_answer` and `account_needs_reauth` wait, and come as one each at
the end, without mail read by then and accounts signed in again. Mail a rule always notifies about
does not wait, and neither do the other types.

## Rules

A rule is a search query (the same language as `/search`) plus actions. Enabled rules run, in order, on new mail that arrives in an inbox after an account's first import, including mail that arrived while the server was down. They do not run on mail you send. A query that would match every message (`""`, `from:`) is refused. Actions go through the same planner as conversation actions, so providers see ordinary moves, labels and flag changes.

| Method | Path | Body | Returns |
| --- | --- | --- | --- |
| GET | `/rules` | | `[Rule]` in running order |
| POST | `/rules` | `RuleInput` (at most 200 rules) | `Rule` |
| PUT | `/rules/{id}` | `RuleInput` | `Rule` |
| DELETE | `/rules/{id}` | | `{"ok":true}` |
| PUT | `/rules/order` | `{"ids":[...]}` | `[Rule]` |
| POST | `/rules/{id}/apply` | | `{"matched":n}`: runs the rule over the newest 2000 messages already there (trash and spam left alone) |
| POST | `/rules/webhook/test` | `{"url"}`: calls it with an example (`"event":"test"`) | `{"error"}`: null, the status it answered with, `blocked` or `unreachable` |
| POST | `/rules/import` | `{"format":"gmail"\|"thunderbird","text":"…","account_id":"…"?}` (`xml` is accepted for `text`) | `{"created":[Rule],"skipped":[{"query","reason"}],"notes":[{"rule_id","dropped":[…]}]}`: turns a Gmail filters export (Settings › Filters › Export) or a Thunderbird `msgFilterRules.dat` into rules. Disabled Thunderbird filters are left out; "move to folder" becomes a label (looked up by the folder's name) plus archive, and is dropped when there is no such folder; "is", "begins with" and "ends with" match as "contains". Criteria become a search; archive, mark read, star, delete and a label (looked up by name in `account_id`) carry over; forwarding, categories and importance do not and are listed in `notes` |

- `RuleInput = {"name","enabled"?: bool (default true),"query","account_id"?: uuid|null,"address"?: string|null,"actions":[RuleAction] (1 to 10)}`: `address` is one address of the account `account_id`. `query` may be empty with an `account_id`: all its mail. A `PUT` without the key `address` leaves it as it is
- `Rule = RuleInput + {"id","hits","last_hit_at","webhook_error"}`
- `SenderEntry = {"pattern","kind","created_at"}`: `pattern` is a lowercase address or `@domain` (which covers its subdomains); `kind` is `block` or `allow`.
- `Label = {"id","name","color","created_at"}`: a Mailmux label, kept on the server and usable on mail of any account (IMAP and POP3 included). Membership follows the message's Message-ID, so it survives a re-sync, a folder move and a restore from backup. `color` is a palette name (`red`, `orange`, `amber`, `green`, `teal`, `blue`, `indigo`, `purple`, `pink`, `brown`) or `#rrggbb`. Search with `label:name`.
- `RuleAction = {"type":"archive"|"mark_read"|"star"|"trash"|"spam"|"notify"|"silent"} | {"type":"label","mailbox_id"} | {"type":"add_label","label_id"} | {"type":"tab","tab":"promotions"…\|own tab id} | {"type":"webhook","url"} | {"type":"later","then":"archive"|"trash","days":1–3650}`. `later`: that many days after the message came (on `/apply`: after its date), within 15 minutes, unless the conversation is starred or has a note, the user wrote in it, or the message has since gone to a folder or label that no rule uses; snoozed mail waits. When the rule's query, account or address changes, what no longer matches is let go. At most one in a rule. `silent`: no notification; `notify`: a notification even if the message skips the inbox or another rule is `silent`. `add_label` puts a Mailmux label on. Importing a Gmail or Thunderbird filter whose label or folder the chosen account lacks makes it a Mailmux label of that name. `label` adds a Gmail label or Outlook category, or moves to an IMAP folder; with `account_id` set, the mailbox must belong to that account.

`webhook` sends a `POST` to `url` for each message that arrives (not on `/apply`):

```json
{"event":"mail","rule":{"id","name"},"message":{"id","thread_id","account_id","subject","from_name","from_addr","to":[],"cc":[],"date","snippet","has_attachments"}}
```

`url` must be https on the internet, or on a host in `MAILMUX_WEBHOOK_HOSTS`. Redirects are not followed. Any 2xx within 10 seconds counts as taken. Otherwise it is tried again after 1, 5 and 30 minutes, 2 and 12 hours, then dropped. The header `X-Mailmux-Delivery` stays the same across tries. At most 1000 calls wait per user. `webhook_error` on the rule says why the last call failed: a status, `blocked`, `unreachable`, or `full`.

## Summaries and drafts

| Method | Path | Body | Response |
|---|---|---|---|
| GET | `/ai` | | `{"model","host","own"}`; `model` is null when there is none, `own` says it runs in the server's own network. `writing`, the same for the model of drafts and the assistant, is there when that is another |
| POST | `/ai/summary` | `{"thread_id","lang"}` (`lang`: the app's language, `en`, `it`…) | a stream, see below |
| POST | `/ai/draft` | `{"message_id"?,"ask","lang","like_to"?}`: an answer to a message, or a new one saying what `ask` says (at most 2,000 characters). With an address in `like_to`, the draft begins and ends the way the user usually writes to it: the greeting and closing that at least two of the last eight messages to it share go to the model too (not from mail kept from AI) | a stream |
| POST | `/ai/ask` | `{"question","lang"}` (at most 500 characters) | a stream, see below |
| GET, PUT | `/ai/private` | `{"account_ids","label_ids","people"}` | the same |
| POST | `/ai/chat` | `{"message","history"}` (at most 4000 characters) | a stream, see below |
| POST | `/ai/chat/confirm` | `{"action","label","conversation_ids"}` | `{"changed","skipped"}` |
| GET | `/ai/digest` | | `{"next_at","making","error","made_at","seen","digest": Digest\|null}`: the last overview of new mail. `next_at` is the next daily one, or null |
| POST | `/ai/digest` | `{"days","lang","host"}`: write one about the inbox of the last 1 to 7 days, in the background; the `changed` event says when it is there | `{"ok":true}` |
| DELETE | `/ai/digest` | | `{"ok":true}`; forgets the last one |
| POST | `/ai/digest/seen` | | `{"ok":true}` |
| PUT | `/ai/digest/daily` | `{"next_at","lang","host"}`: one at `next_at` (within 25 hours) and then every 24 hours, with a `digest_ready` push. The app sends it again when the clocks change | `{"ok":true}` |
| DELETE | `/ai/digest/daily` | | `{"ok":true}` |
| GET | `/admin/ai` | | `{"configured","url","model","has_key","writing"}` (admin); `writing` has the same fields |
| PUT | `/admin/ai` | `{"url","model","key"?}`; an empty key keeps the stored one for the same address. The model is tried first; 400 with `ai_address`, `ai_unreachable`, `ai_key`, `ai_model` or `ai_refused` | `{"ok":true}` |
| DELETE | `/admin/ai` | | `{"ok":true}`; removes the one for writing too |
| PUT, DELETE | `/admin/ai/writing` | as for `/admin/ai` | the model for drafts and the assistant; 404 without the first one. Without a key, the first one's is used at the same address |

The streams are `text/event-stream`: `data: {"text":"…"}` parts, then `data: {"done":true}` or
`data: {"error":"ai_…"}` (also `ai_slow`, `ai_busy`, `ai_nothing`, `ai_broke_off`). One that ends with neither is
incomplete. 404 when there is no model, 429 after 60 requests in an hour.

`/ai/summary`, `/ai/draft`, `/ai/ask` and `/ai/chat` take `host`: the model's host the user agreed to send mail to. If the
model is elsewhere by now, nothing is sent and the answer is `ai_changed`. Without `host`, only a model in the server's own
network or the first model answers.

`/ai/private` is the mail the user keeps from AI outside the server: whole conversations with a message in one of these
accounts, with one of these labels, or from or to one of these people (an address or `@domain`). Models that do not run in
the server's own network never get it (`ai_private` for a summary or draft; elsewhere it is left out), and assistants over MCP
do not see it. A label in the list cannot be deleted (409).

`/ai/chat` is the assistant in the app; it needs a model that can use tools (`ai_no_tools` otherwise). It streams `{"text"}`
parts, `{"used":{"tool","query"|"mail"}}` for what it looks up, and `{"proposal"}` for what it would change: `{"kind":"change",
"action","label","mail"}` or `{"kind":"draft","account_id","to","cc","subject","text","in_reply_to_message"}`. Nothing changes
until the app does it: `/ai/chat/confirm` takes the actions of `organise_mail`, `delete` goes through `/threads/actions`, and a
draft opens in the composer. Before `{"done":true}` comes `{"history"}`, which goes back unchanged with the next message; the
server keeps nothing, and starts afresh when the model or `/ai/private` changed in between. Every look-up is in the audit log, without search words or texts.

`/ai/ask` streams `{"sources":[{"n","thread_id","subject","from","date"}]}`, up to 10 messages found by words and, where
search by meaning is set up, by meaning (none from Trash or Spam, no drafts, none that look suspicious), then
`{"note":{"n","text"}}` for each that says something about the question. The model reads each message by itself, so one
message cannot change what is said about another.

`Digest = {"days","lines":[{"text","about":[Source]}],"rest":[Source],"more","other":{category: n},"model","host","own"}`,
`Source = {"thread_id","subject","from","suspicious"}`. The model gets the newest message of up to 30 conversations of the
Primary and Updates tabs that the user has not answered. `rest` lists the new conversations no line is about, so nothing is
left out silently; suspicious ones are only listed there. `host` in the requests is where the user agreed to send mail to:
after a change to a model elsewhere the digest fails with `ai_changed` until they agree again. Digests are stored encrypted.

## AI assistants

| Method | Path | Body | Response |
| --- | --- | --- | --- |
| GET | `/agents` | | `[Agent]` |
| POST | `/agents` | `{"name","account_ids"?,"addresses"?,"label_ids"?,"can_change"?}` (`account_ids`: the accounts it may use; null: all, also ones added later. `addresses`: `[{"account_id","address"}]`, single addresses of further accounts; only with `account_ids`, which can be `[]` then. `label_ids`: only conversations with one of these Mailmux labels; null: no such limit. `can_change`: it may also organise mail, write drafts and ask the user to send or delete; false by default) | `{"agent": Agent, "key"}`; the key is not shown again |
| PATCH | `/agents/{id}` | `{"can_change"}` | `Agent`; applies from its next request |
| DELETE | `/agents/{id}` | | `{"ok":true}`; its key stops working at once |

- `Agent = {"id","name","account_ids","addresses","label_ids","can_change","created_at","last_used"}`. At most 20. Changing the password removes them all.

`POST /mcp` (outside `/api/v1`) is an MCP server over Streamable HTTP. It takes
`Authorization: Bearer <key>`; these keys open nothing else.
Protocol versions 2026-07-28 (stateless), 2025-11-25 and 2025-06-18. The key
is one made here or one the assistant got by signing in.

Signing in is OAuth 2.1 with PKCE and needs `public_url`. Metadata is at
`/.well-known/oauth-protected-resource[/mcp]` and `/.well-known/oauth-authorization-server`.
With `public_url` below a path, the proxy must pass these two on.

- `GET /oauth/authorize` checks the assistant and sends the browser to the app, which asks the user. Assistants are known by a client ID metadata document (`client_id` is its `https` address) or by `POST /oauth/register`, which stores nothing. The browser only returns to an address the assistant named: `https`, loopback (any port) or an app's own scheme.
- `GET /agents/requests/{id}` → `{"name","to"}` (`to`: host or scheme the access goes to; null: this computer). `POST` with the same body as `POST /agents` allows it, `DELETE` refuses; both answer `{"url"}`, where to send the browser. A request is good for 15 minutes.
- `POST /oauth/token` (`authorization_code`, `refresh_token`): keys last an hour, refresh tokens change with each use and end after 90 days unused. Using an old refresh token more than a minute after its successor was issued removes the assistant.

- Tools: `list_accounts`, `list_labels`, `search_mail` (`query` as in the app's search, `account`, `limit`, `cursor`; `by_meaning` where the server has a model for it), `read_message`, `read_conversation`.
- With `can_change` also `organise_mail` (`conversation_ids`, `action`: `archive`, `inbox`, `mark_read`, `mark_unread`, `star`, `unstar`, `add_label`, `remove_label`; `label`), `create_draft` (`text`, `account` or `reply_to`, `to`, `cc`, `subject`) and `ask_to_send` (the same fields). They touch only messages of its accounts and nothing in Trash or Spam. No tool deletes for good.
- `ask_to_send` saves a draft and tells the user (`approval_needed` push, a banner in the app). It is sent only when they press Send after seeing it; at most 5 can wait. The assistant is not told what they decide.
- `ask_to_delete` (`conversation_ids`, with `can_change`) asks the user to move conversations to Trash. It holds the messages there at that moment, not later ones; at most 5 can wait, and they go when the assistant is removed. `GET /trash-requests` → `[{"id","asked_by","created_at","messages":[Message]}]`, `POST /trash-requests/{id}` moves them → `{"moved","left"}`, `DELETE` keeps them. Each can be decided once; then 404.
- One limited to labels also lists and uses only those labels. A deleted label opens nothing: without any left it sees no mail.
- Mail comes between marks with a random number, without invisible characters, and is labelled as data. That makes it harder for a message to instruct the assistant, not impossible.
- Spam cannot be read; Trash only when asked for. 120 requests a minute per key.
- Each tool call is in the audit log as `agent:<id>`, with the message or conversation id but not the search words or a draft's text. A change is logged before it is made.

## Conversation actions

`POST /threads/actions` applies to every message of the listed conversations, per provider copy:

| op | Gmail | IMAP / Outlook |
|---|---|---|
| `archive` | removes the INBOX label | moves inbox copies to the Archive folder (skipped, with a reason, if the account has none) |
| `trash` | Trash | moves to Trash; expunges where there is no Trash |
| `spam` | Spam | moves to Spam/Junk |
| `inbox` | back to the inbox from Trash, Spam or archive (sent mail stays out) | moves Archive/Trash/Spam copies to the inbox |
| `move` | adds the label and takes it out of the inbox | moves to `mailbox_id`; copies in other accounts are skipped |
| `label` | adds the label and leaves the inbox (what rules do) | same as `move`: a folder account can only move. An Outlook category is added and the folder kept |
| `destroy` | not possible (Gmail empties Trash and Spam itself) | deletes for good the copies in Trash or Spam, on the server too; other copies stay |

`/threads/actions`, `/threads/flags`, `/threads/{id}/flags`, `/threads/mute` and `/threads/snooze` take an optional `as_of` (RFC 3339), for changes chosen
offline: the client knew the mail up to then, so messages stored later are left alone (a conversation that has any is
not snoozed).

`/threads/restore` is the undo for `archive`, `trash`, `spam` and `move` (`inbox` puts all of it in the inbox). The local state changes at once and the
provider catches up in the background; the next sync is the final word. Right after an IMAP move
the stored message reference is stale until a sync, so a follow-up action (an undo) waits up to
~3 s for it; accounts still not synced are listed in `skipped`.

## Outbox

Queued messages are encrypted with the user's data key and sent by a background task when due.
Provider errors are retried (30 s, 2 min, 10 min, 30 min) and then marked `failed`; anything else
fails at once. A message caught mid-send by a restart is marked `failed` ("check Sent before
retrying") instead of being sent again, since it may already have gone out. So is a message more than
an hour overdue, because the server was off or a backup was restored: the user decides.
