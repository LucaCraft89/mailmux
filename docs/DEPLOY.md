# Deploying Mailmux with Docker Compose

You need Docker with the Compose plugin, a domain name, and a reverse proxy
that terminates TLS (Caddy, Traefik, NPMplus, Cloudflare Tunnel...).

## First run

```bash
git clone https://github.com/LucaCraft89/mailmux && cd mailmux
deploy/setup.sh https://mail.example.org
docker compose up -d
```

`setup.sh` creates:

- `secrets/pg_superuser_password` and `secrets/mailmux_db_password`: random
  database passwords. The application role is not a superuser, so row-level
  security applies to it.
- `secrets/mailmux_master_key`: the key that encrypts stored credentials,
  OAuth tokens, drafts and attachments. **Copy it off the machine right away**
  (password manager or paper). A backup without it cannot be decrypted, and
  losing it means re-adding every account.
- `.env`: the public URL, the interface the port binds to, and trusted proxies.

It never overwrites an existing secret, so running it again is safe.

Then open the public URL. The first visit asks you to create the admin account.

### Without building

This builds Mailmux on your machine, which takes a while and several GB of disk
space. Releases come with ready-made images for x86-64 and ARM; to use one, run the setup as

```bash
MAILMUX_IMAGE=ghcr.io/lucacraft89/mailmux:latest deploy/setup.sh https://mail.example.org
```

`latest-ocr` also [reads scans](#search-in-scans-optional). A version number in
place of `latest` stays at that version. Each release lists every
library in it (`mailmux-….spdx.json`).

## Reverse proxy

The server listens on `127.0.0.1:8080` by default: plain HTTP, not reachable
from other machines. Point your proxy there, for example with Caddy:

```
mail.example.org {
    reverse_proxy 127.0.0.1:8080
}
```

The `/api/v1/events` endpoint is a long-lived Server-Sent Events stream, so turn
off response buffering if your proxy buffers by default (nginx:
`proxy_buffering off;`). Its limit on request size may stay at the usual 1 MB: the
app sends larger files in pieces.

If the proxy runs on another machine, set `MAILMUX_BIND=0.0.0.0` in `.env` and
firewall port 8080 to the proxy. If it runs in a Docker network, attach it to
this project's network instead of publishing the port.

Put the proxy's address in `MAILMUX_TRUSTED_PROXIES` (comma-separated) so login
rate limiting sees real client addresses rather than the proxy's.

## Gmail

Sign-in with Google needs an OAuth client you create yourself; see
[GMAIL.md](GMAIL.md). The redirect URI is
`https://mail.example.org/api/v1/oauth/google/callback`.

## Single sign-on

People can sign in through Authentik, Keycloak, Authelia, Google or another OpenID Connect provider. `MAILMUX_PUBLIC_URL` must be set.

1. In Mailmux, open Administration → Single sign-on and copy the redirect URI.
2. At the provider, create a confidential web application (authorization code flow) with that redirect URI.
3. Back in Mailmux, enter the issuer address, client ID and client secret.
4. Each user links their account in Settings → Security, after typing their Mailmux password.

Mailmux never creates users this way and never matches them by e-mail address. Signing in through the provider skips Mailmux's own two-factor code, so turn on two-factor login there. The provider must be reachable over `https` with a certificate from a public authority.

## Search in scans (optional)

Search finds the text in PDF, Office and text files. To also find it in
scanned PDF files and photos, add this line to `.env` and rebuild with
`docker compose up -d --build`:

```bash
MAILMUX_VARIANT=ocr
```

This image adds Tesseract and Poppler to a small Debian instead of the bare
standard one, so it is larger (about 400 MB instead of 170) and needs updating
more often. Mail that is
already there is read too, newest first, one page at a time at low priority:
a page takes about a second, and a large mailbox can take hours. Of each file
the first 10 pages are read, and of each message the first 10 files.

It reads English and Italian. For others, build with
`docker compose build --build-arg OCR_LANGUAGES=eng+ita+deu`, using [Tesseract's codes](https://tesseract-ocr.github.io/tessdoc/Data-Files-in-different-versions.html). Outside Docker, install `tesseract` and `pdftoppm` and
set `MAILMUX_OCR=eng+ita`.

## Virus scan (optional)

[ClamAV](https://www.clamav.net) can check attachments on your own server; no
file leaves it. Add to `.env`

```bash
COMPOSE_PROFILES=antivirus
MAILMUX_CLAMAV=clamav
```

and run `docker compose up -d` (several profiles: `COMPOSE_PROFILES=ai,antivirus`).
The first start downloads the list of known viruses and takes some minutes. ClamAV keeps
that list in memory: its makers ask for 3 GB at least, 4 GB better. A ClamAV that runs
elsewhere works too, as `host:port`; the files travel to it unencrypted.

Files are checked when a message is opened and again when one is downloaded or
forwarded, because a new virus is often unknown on the day it arrives. An infected
file is marked, comes out only after a warning, and is not forwarded. When
ClamAV is down, files can still be downloaded and the app says they could
not be checked.

It finds known viruses only. New ones, password-protected archives and links to bad sites
pass, so "no known virus found" does not mean a file is safe.

## Proton Mail (optional)

See [PROTON.md](PROTON.md).

## Search by meaning (optional)

Search can also find mail that says the same thing in other words or in
another language: `electricity bill` finds "Fattura luce". A small language
model does this on your own server, without a graphics card, and no mail
leaves it. Add to `.env`

```bash
COMPOSE_PROFILES=ai
MAILMUX_AI_URL=http://ollama:11434
```

and run `docker compose up -d`. Mailmux has Ollama download the model
(EmbeddingGemma, about 620 MB; [Google's terms](https://ai.google.dev/gemma/terms)
apply), then reads your mail in the background, newest first. A message takes
up to about half a second on four cores and Mailmux rests as long as it works,
so 100,000 messages can take a day. Allow about 1 GB of memory and 4 KB of
database per message.

Afterwards a search shows the switch **By meaning**. Ordinary words are looked
for by meaning; `from:`, `after:`, `"exact phrases"` and `-excluded` still work
as filters. The start of each message is read (about 1,500 characters), not its attachments.

`MAILMUX_EMBED_MODEL` picks another of [Ollama's embedding models](https://ollama.com/search?c=embedding);
all mail is then read again. `MAILMUX_AI_URL` may also point to another machine or to a
different server with OpenAI's `/v1/embeddings`, which then gets to read your mail, except what users keep from AI outside
the server (Settings, Keep mail from AI); that mail is then not found by meaning.

## Summaries and drafts (optional)

A language model can summarise a conversation and draft messages. It runs only
when a user presses the button, gets the text of that one conversation (not the
contents of attachments), and sends nothing itself. Set it up in the app under
**Administration → AI**:

- **On your own server:** add `COMPOSE_PROFILES=ai` to `.env`, run
  `docker compose up -d`, then `docker compose exec ollama ollama pull gemma3:4b`
  (3.3 GB). Address `http://ollama:11434`, model `gemma3:4b`, no key. No mail
  leaves the server. It needs about 6 GB of memory for the model. On
  four cores a draft took about 10 seconds and the summary of a short
  conversation 30 to 60; a long conversation takes minutes. Smaller models
  (`gemma3:1b`) made too many mistakes to be useful.
- **At a provider:** any with OpenAI's chat API. Enter the address from its
  documentation (`https://…/v1`), the model's name and your API key, which is
  stored encrypted. The provider gets to read those conversations and may
  charge for them; each user agrees once before the first one is sent.

Without encryption (`http://`) only addresses in your own network are accepted.
An Ollama you run elsewhere needs `OLLAMA_CONTEXT_LENGTH=12288`, or it drops the
start of long conversations.

The **assistant** looks things up in the mail and proposes changes, which the
user confirms. It needs a model that can use tools; `gemma3` cannot, and the
app says so. In tests `qwen2.5:7b` (4.7 GB) worked but often gave up too early
and took up to a minute and a half per question on four cores: for the assistant
a larger model, on a graphics card or at a provider, is worth it.

Under **Another model for writing** you can name a second model for drafts and the
assistant, on your server or at a provider; summaries, questions and the digest
stay with the first. A second model on the same machine needs its own memory.
Users agree to each company by itself.

Each user can ask 60 times an hour, and can hide
the buttons in Settings.

## Updating

```bash
git pull
docker compose build mailmux
docker compose up -d
```

With a ready-made image, `docker compose pull mailmux` takes the place of the build.

Database migrations run automatically on start.

## Backups

The server backs itself up every 24 hours into `/var/lib/mailmux/backups`
(the `data` volume) and keeps the newest 14. It also takes one before a new
version changes the database. A backup holds only what cannot be downloaded
again from your mail providers: users and their passwords, account sign-ins,
server settings, rules, contacts, labels, account groups, app settings,
drafts, scheduled sends and the attachments those still need. Mail itself is
not in it: after a restore every account syncs again from the provider.

Each file is encrypted with the master key, so it is safe to copy anywhere,
and useless without the key. Keep the key apart from the backups.

| Variable | Default | |
|---|---|---|
| `MAILMUX_BACKUP_DIR` | `/var/lib/mailmux/backups` | Mount another disk or a share here: a backup on the same volume dies with it |
| `MAILMUX_BACKUP_INTERVAL_HOURS` | `24` | `0` turns backups off, including the one before an upgrade |
| `MAILMUX_BACKUP_KEEP` | `14` | Older backups are deleted |

In Administration, Backups an admin can have each backup copied to a WebDAV
folder (Nextcloud, a NAS) or an S3 bucket. Do this unless the backup folder is
on another machine. The newest copies are kept, as many as here; nothing else
there is touched. A copy that fails is tried again every hour, and admins get a
warning after a day.

An admin can list backups, take one now and download one from the API
(`/api/v1/admin/backups`, see [API.md](API.md)), or from the shell:

```bash
docker compose exec mailmux mailmux backup
```

### Restoring

Restore needs the same master key and an empty database.

1. On the new machine, put the old key at `secrets/mailmux_master_key`
   before running `deploy/setup.sh` (it keeps an existing key).
2. Start only the database: `docker compose up -d db`.
3. Restore:
   ```bash
   docker compose run --rm -v "$PWD/mailmux-20261220T030000Z.mmbak:/restore.mmbak:ro" mailmux restore /restore.mmbak
   ```
4. Start the server: `docker compose up -d`. Everyone signs in again, and each
   account downloads its mail again from the provider. Rules do not run on
   that first download. A send that was going out at backup time waits in
   Scheduled as failed, so it is never sent twice without you choosing to.

Snoozed conversations belong to the mail copy, so they are not restored.

Whole-machine snapshots (Proxmox Backup Server, vzdump) are a good second
layer; for those, also keep `secrets/mailmux_master_key` somewhere else.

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

## Clock

A clock that is wrong by more than about 30 seconds refuses two-factor codes
and sends scheduled mail at the wrong time. Mailmux asks a public time server
(`time.cloudflare.com`, UDP port 123) every six hours and shows admins a
warning if the clock is off. It cannot set the clock: containers use the
host's, so turn on time synchronisation there (`timedatectl set-ntp true`).
`MAILMUX_TIME_SERVER` in `.env` names another server, or `off` for none. If
the port is blocked there is no warning.

## Webhooks

A rule can call another server when mail arrives. By default only `https`
addresses on the internet can be called, so that nobody uses Mailmux to poke
around your network. To reach your own services, such as Home Assistant or
n8n, list them in `.env`:

```bash
MAILMUX_WEBHOOK_HOSTS=homeassistant.lan:8123,192.168.1.20
```

Without a port every port of that host is allowed, and plain `http` is too.
Every user of this Mailmux can then make rules that call them.

## Signed mail

S/MIME signatures count when an authority in Mozilla's list for email issued
the certificate. That list is built in and updated with Mailmux. If your
company or certified mail provider has its own authority, put its certificates
(PEM, several in one file are fine) in the data volume and name the file in
`.env`:

```bash
MAILMUX_SMIME_CA_FILE=/var/lib/mailmux/smime-ca.pem
```

The server does not start if it cannot read the file.

## Health

`docker compose ps` shows each container's health. The server answers
`/healthz` (process up) and `/readyz` (database reachable).
