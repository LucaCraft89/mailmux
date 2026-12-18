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
`proxy_buffering off;`).

If the proxy runs on another machine, set `MAILMUX_BIND=0.0.0.0` in `.env` and
firewall port 8080 to the proxy. If it runs in a Docker network, attach it to
this project's network instead of publishing the port.

Put the proxy's address in `MAILMUX_TRUSTED_PROXIES` (comma-separated) so login
rate limiting sees real client addresses rather than the proxy's.

## Gmail

Sign-in with Google needs an OAuth client you create yourself; see
[GMAIL.md](GMAIL.md). The redirect URI is
`https://mail.example.org/api/v1/oauth/google/callback`.

## Updating

```bash
git pull
docker compose build mailmux
docker compose up -d
```

Database migrations run automatically on start.

## Backups

Back up both volumes and the master key:

- the Postgres database: `docker compose exec db pg_dump -U postgres mailmux > mailmux.sql`
- the `data` volume: encrypted attachment and message blobs
- `secrets/mailmux_master_key`, stored separately from the backups

## Health

`docker compose ps` shows each container's health. The server answers
`/healthz` (process up) and `/readyz` (database reachable).
