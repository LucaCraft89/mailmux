#!/bin/bash
# Installs or updates Mailmux without Docker, on Debian 13 or Ubuntu 24.04:
# in a Proxmox container (deploy/proxmox.sh does it all), a VM or on a server.
#
#   install.sh https://mail.example.org     installs
#   install.sh                              updates, keeping every setting
#
# MAILMUX_VERSION=0.1.0 takes that version instead of the newest,
# MAILMUX_TARBALL=file one that is here already.
set -euo pipefail
repo=LucaCraft89/mailmux
conf=/etc/mailmux

die() { echo "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "Run this as root."
. /etc/os-release
case "$ID $VERSION_ID" in
  "debian 13" | "ubuntu 24.04" | "ubuntu 26.04") ;;
  *) die "This needs Debian 13 or Ubuntu 24.04. Elsewhere use Docker." ;;
esac
[ -d /run/systemd/system ] || die "This needs systemd."

url=${1:-}
if [ -f $conf/mailmux.env ]; then
  [ -z "$url" ] || echo "$conf/mailmux.env exists: its settings stay."
elif [[ ! $url =~ ^https://.+\..+ && ! $url =~ ^http://[0-9a-zA-Z.:-]+$ ]]; then
  die "usage: $0 https://your-mailmux-host"
fi

# Another program there would answer in Mailmux's place.
port=$(sed -n 's/^MAILMUX_LISTEN=.*:\([0-9]*\)$/\1/p' $conf/mailmux.env 2> /dev/null || true)
port=${port:-${MAILMUX_PORT:-8080}}
if ! systemctl -q is-active mailmux && (exec 3<> "/dev/tcp/127.0.0.1/$port") 2> /dev/null; then
  die "Another program uses port $port. Stop it, or pick another port: MAILMUX_LISTEN in $conf/mailmux.env, or MAILMUX_PORT=8081 in front of this command the first time."
fi

echo "== Packages"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
pg=$(apt-cache depends postgresql | sed -n 's/.*Depends: postgresql-\([0-9]*\)$/\1/p' | head -1)
apt-get install -qy --no-install-recommends ca-certificates curl postgresql "postgresql-$pg-pgvector" > /dev/null 2>&1

echo "== Mailmux"
# /tmp may refuse to run programs.
tmp=$(mktemp -d -p /var/tmp)
trap 'rm -rf "$tmp"' EXIT
if [ -n "${MAILMUX_TARBALL:-}" ]; then
  tar -xzf "$MAILMUX_TARBALL" -C "$tmp"
else
  version=${MAILMUX_VERSION:-$(curl -fsSL "https://api.github.com/repos/$repo/releases?per_page=1" | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -1)}
  [ -n "$version" ] || die "No release found."
  name=mailmux-$version-server-linux-$(uname -m).tar.gz
  from=https://github.com/$repo/releases/download/v$version
  curl -fsSL -o "$tmp/$name" "$from/$name"
  curl -fsSL -o "$tmp/SHA256SUMS" "$from/SHA256SUMS"
  (cd "$tmp" && grep "  $name\$" SHA256SUMS | sha256sum -c --quiet -)
  tar -xzf "$tmp/$name" -C "$tmp"
fi
new=$tmp/mailmux
[ -x "$new/mailmux" ] || die "That file does not hold the server."

id mailmux > /dev/null 2>&1 || useradd --system --home-dir /var/lib/mailmux --shell /usr/sbin/nologin mailmux
install -d -m 750 -o root -g mailmux $conf

echo "== Database"
systemctl start postgresql
as_postgres() { (cd / && runuser -u postgres -- "$@"); }
if [ "$(as_postgres psql -Atc "SELECT 1 FROM pg_database WHERE datname = 'mailmux'")" != 1 ]; then
  # No password: the system user of the same name signs in through the socket.
  as_postgres psql -qAtc "SELECT 1 FROM pg_roles WHERE rolname = 'mailmux'" | grep 1 > /dev/null || as_postgres createuser mailmux
  as_postgres createdb -O mailmux mailmux
fi
as_postgres psql -q -d mailmux -v ON_ERROR_STOP=1 2> /dev/null <<'SQL'
CREATE EXTENSION IF NOT EXISTS vector;
CREATE EXTENSION IF NOT EXISTS unaccent;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
SQL

dbport=$(as_postgres psql -Atc 'SHOW port')

fresh=
if [ ! -s $conf/master.key ]; then
  fresh=1
  "$new/mailmux" gen-key > "$tmp/key" 2> /dev/null
  install -m 640 -o root -g mailmux "$tmp/key" $conf/master.key
fi
if [ ! -f $conf/mailmux.env ]; then
  cat > "$tmp/env" <<EOF
# Mailmux settings. After a change: systemctl restart mailmux
# All of them: https://lucacraft89.github.io/mailmux/admin/configuration

# The address people open.
MAILMUX_PUBLIC_URL=$url

# Where the server listens. 127.0.0.1:8080 if the reverse proxy runs on this
# machine too.
MAILMUX_LISTEN=0.0.0.0:$port

# Reverse proxies that may say who the visitor is: their addresses, or
# "private" for all in private networks.
MAILMUX_TRUSTED_PROXIES=private

MAILMUX_DATABASE_URL=postgres://mailmux@localhost:$dbport/mailmux?host=/run/postgresql
EOF
  install -m 640 -o root -g mailmux "$tmp/env" $conf/mailmux.env
fi

systemctl stop mailmux 2> /dev/null || true
install -m 755 "$new/mailmux" /usr/local/bin/mailmux
rm -rf /usr/share/mailmux/web
mkdir -p /usr/share/mailmux
cp -R "$new/web" /usr/share/mailmux/web
install -m 644 "$new/mailmux.service" /etc/systemd/system/mailmux.service
install -m 755 "$new/install.sh" /usr/local/bin/mailmux-update
systemctl daemon-reload
systemctl enable -q postgresql mailmux
systemctl start mailmux

echo "== Waiting for the server"
port=$(sed -n 's/^MAILMUX_LISTEN=.*:\([0-9]*\)$/\1/p' $conf/mailmux.env)
for _ in $(seq 60); do
  if curl -fs -o /dev/null "http://127.0.0.1:${port:-8080}/readyz"; then
    echo
    echo "Mailmux $(mailmux version) is running on port ${port:-8080}."
    if [ -n "$fresh" ]; then
      echo
      echo "This is the master key. Save it somewhere OFF this machine now, in a"
      echo "password manager or on paper. A backup cannot be opened without it."
      echo
      echo "    $(cat $conf/master.key)"
      echo
      echo "Point your reverse proxy to http://$(hostname -I | cut -d' ' -f1):${port:-8080}, then open"
      echo "$(sed -n 's/^MAILMUX_PUBLIC_URL=//p' $conf/mailmux.env) and create the admin account."
      echo "Settings: $conf/mailmux.env    Updates: mailmux-update"
    fi
    exit 0
  fi
  sleep 1
done
journalctl -u mailmux -n 30 --no-pager >&2
die "The server did not start; its last messages are above."
