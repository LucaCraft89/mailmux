#!/bin/bash
# Installs or updates Mailmux without Docker, on Debian 13 or Ubuntu 24.04:
# in a Proxmox container (deploy/proxmox.sh does it all), a VM or on a server.
#
#   install.sh https://mail.example.org     installs
#   install.sh                              updates, keeping every setting
#   install.sh --rollback                   goes back to before the last update
#
# An update that does not start goes back by itself.
#
# MAILMUX_VERSION=0.1.0 takes that version instead of the newest,
# MAILMUX_TARBALL=file one that is here already.
#
# Inside Mailmux it is mailmux-update.service that runs this as root, with
# --requested: the server may ask for "update", "rollback" or "clean" and has
# no other say, least of all in what is installed.
set -euo pipefail
umask 022
repo=LucaCraft89/mailmux
conf=/etc/mailmux
state=/var/lib/mailmux-update
asked=/run/mailmux-update/request
from=
to=
requested=

# What the page in Mailmux shows. The words are ours, never what a server said.
status() { # running|done|failed|rolled_back, step or reason
  [ -d $state ] || return 0
  printf '{"status":"%s","step":"%s","from":"%s","to":"%s","at":%s}\n' "$1" "$2" "$from" "$to" "$(date +%s)" > $state/status.new
  mv -f $state/status.new $state/status.json
}
die() { # reason, message
  status failed "$1"
  echo "$2" >&2
  exit 1
}
[ "$(id -u)" = 0 ] || die system "Run this as root."
. /etc/os-release
case "$ID $VERSION_ID" in
  "debian 13" | "ubuntu 24.04" | "ubuntu 26.04") ;;
  *) die system "This needs Debian 13 or Ubuntu 24.04. Elsewhere use Docker." ;;
esac
[ -d /run/systemd/system ] || die system "This needs systemd."

mode=install
unpacked=
case "${1:-}" in
  --rollback | --clean) mode=${1#--}; shift ;;
  --requested)
    requested=1
    shift
    # The folder is the server's: take one plain word, and never twice.
    word=
    if [ -f $asked ] && [ ! -L $asked ]; then word=$(timeout 2 head -c 16 $asked | tr -dc a-z || true); fi
    rm -rf $asked
    case "$word" in
      update) ;;
      rollback | clean) mode=$word ;;
      *) echo "Nothing was asked for."; exit 0 ;;
    esac
    ;;
  # What the older installer has unpacked; the newer one goes on.
  --unpacked) unpacked=$2; requested=$3; shift 3 ;;
esac

if [ -f $conf/mailmux.env ]; then
  mkdir -p $state
  exec 9> $state/lock
  # The one that goes on holds the lock already.
  [ -n "$unpacked" ] || flock -n 9 || { echo "An update is running already." >&2; exit 1; }
fi

as_postgres() { (cd / && runuser -u postgres -- "$@"); }
sql() { as_postgres psql -qAt -v ON_ERROR_STOP=1 "$@"; }
listen_port() { sed -n 's/^MAILMUX_LISTEN=.*:\([0-9]*\)$/\1/p' $conf/mailmux.env 2> /dev/null || true; }
installed() { /usr/local/bin/mailmux version 2> /dev/null || true; }
newer() { dpkg --compare-versions "${1//-/\~}" gt "${2//-/\~}"; }
no_connections() { sql -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '$1'" > /dev/null; }

# Until the server answers. A large database can take minutes to upgrade, but
# one that keeps crashing will not get better.
wait_ready() {
  local port was
  port=$(listen_port)
  was=$(systemctl show -P NRestarts mailmux)
  for _ in $(seq 900); do
    if curl -fs -m 5 -o /dev/null "http://127.0.0.1:${port:-8080}/readyz"; then return 0; fi
    if systemctl -q is-failed mailmux || [ $(($(systemctl show -P NRestarts mailmux) - was)) -ge 3 ]; then return 1; fi
    sleep 1
  done
  return 1
}

put_files() { # folder that holds them
  install -m 755 "$1/mailmux" /usr/local/bin/mailmux
  mkdir -p /usr/share/mailmux
  rm -rf /usr/share/mailmux/web
  cp -R "$1/web" /usr/share/mailmux/web
  install -m 644 "$1/mailmux.service" /etc/systemd/system/mailmux.service
  install -m 755 "$1/install.sh" /usr/local/bin/mailmux-update
  if [ -f "$1/mailmux-update.path" ]; then
    install -m 644 "$1/mailmux-update.path" "$1/mailmux-update.service" /etc/systemd/system/
    install -m 644 "$1/mailmux-tmpfiles.conf" /etc/tmpfiles.d/mailmux.conf
    systemd-tmpfiles --create /etc/tmpfiles.d/mailmux.conf
  fi
  systemctl daemon-reload
  if [ -f "$1/mailmux-update.path" ]; then systemctl enable -q --now mailmux-update.path; fi
}

# Back to $state/previous: the programs, and the database if it was copied.
go_back() {
  status running rollback
  systemctl stop mailmux 2> /dev/null || true
  systemctl start postgresql
  if [ -f $state/previous/database ]; then
    if [ "$(sql -c "SELECT 1 FROM pg_database WHERE datname = 'mailmux_before'")" = 1 ]; then
      sql -c "DROP DATABASE IF EXISTS mailmux_failed"
      no_connections mailmux
      # Not there if an earlier try was cut off in between.
      if [ "$(sql -c "SELECT 1 FROM pg_database WHERE datname = 'mailmux'")" = 1 ]; then
        sql -c "ALTER DATABASE mailmux RENAME TO mailmux_failed"
      fi
      sql -c "ALTER DATABASE mailmux_before RENAME TO mailmux"
    fi
  fi
  put_files $state/previous
  systemctl reset-failed mailmux 2> /dev/null || true
  systemctl start mailmux
  wait_ready || return 1
  sql -c "DROP DATABASE IF EXISTS mailmux_failed"
  rm -rf $state/previous
}

forget_previous() {
  rm -rf $state/previous
  sql -c "DROP DATABASE IF EXISTS mailmux_before" -c "DROP DATABASE IF EXISTS mailmux_failed"
}

case $mode in
  clean)
    # A week is long enough to notice.
    if [ -n "$(find $state/previous -maxdepth 0 -mtime +6 2> /dev/null)" ]; then forget_previous; fi
    exit 0
    ;;
  rollback)
    [ -f $state/previous/version ] || die nothing "There is no earlier version to go back to."
    from=$(installed)
    to=$(cat $state/previous/version)
    echo "== Back to Mailmux $to"
    go_back || die not_started "The server did not start: journalctl -u mailmux"
    status "done" rollback
    echo "Mailmux $(installed) is running."
    exit 0
    ;;
esac

url=${1:-}
fresh=
if [ -f $conf/mailmux.env ]; then
  [ -z "$url" ] || echo "$conf/mailmux.env exists: its settings stay."
  from=$(installed)
else
  fresh=1
  [[ $url =~ ^https://.+\..+ || $url =~ ^http://[0-9a-zA-Z.:-]+$ ]] || die system "usage: $0 https://your-mailmux-host"
fi

# Another program there would answer in Mailmux's place.
port=$(listen_port)
port=${port:-${MAILMUX_PORT:-8080}}
if ! systemctl -q is-active mailmux && (exec 3<> "/dev/tcp/127.0.0.1/$port") 2> /dev/null; then
  die port "Another program uses port $port. Stop it, or pick another port: MAILMUX_LISTEN in $conf/mailmux.env, or MAILMUX_PORT=8081 in front of this command the first time."
fi

if [ -z "$unpacked" ]; then
  status running download
  echo "== Packages"
  export DEBIAN_FRONTEND=noninteractive
  packages() {
    apt-get update -qq
    pg=$(apt-cache depends postgresql | sed -n 's/.*Depends: postgresql-\([0-9]*\)$/\1/p' | head -1)
    apt-get install -qy --no-install-recommends ca-certificates curl postgresql "postgresql-$pg-pgvector" > /dev/null 2>&1
  }
  if [ -n "$fresh" ]; then packages; else command -v curl psql > /dev/null || packages; fi

  echo "== Mailmux"
  # /tmp may refuse to run programs.
  tmp=$(mktemp -d -p /var/tmp mailmux.XXXXXX)
  trap 'rm -rf "$tmp"' EXIT
  if [ -n "${MAILMUX_TARBALL:-}" ]; then
    tar -xzf "$MAILMUX_TARBALL" -C "$tmp"
  else
    version=${MAILMUX_VERSION:-}
    if [ -z "$version" ]; then
      # The newest. A beta only where a beta runs, or while there is nothing else.
      all=$(curl -fsSL "https://api.github.com/repos/$repo/releases?per_page=30" | sed -n 's/.*"tag_name": *"v\([0-9][0-9A-Za-z.-]*\)".*/\1/p' | tr - '~' | sort -V) || all=
      version=$(grep -v '~' <<< "$all" | tail -1 || true)
      if [ -z "$version" ] || [[ $from == *-* ]]; then version=$(tail -1 <<< "$all"); fi
      version=${version//\~/-}
      [ -n "$version" ] || die download "Could not ask GitHub for the newest version. Try again later."
    fi
    to=$version
    if [ -n "$requested" ] && ! newer "$version" "$from"; then die up_to_date "Mailmux $from is the newest."; fi
    name=mailmux-$version-server-linux-$(uname -m).tar.gz
    source=https://github.com/$repo/releases/download/v$version
    curl -fsSL --retry 3 -o "$tmp/SHA256SUMS" "$source/SHA256SUMS" && curl -fsSL --retry 3 -o "$tmp/$name" "$source/$name" ||
      die download "Could not download Mailmux $version. If it is brand new its files are still being built: try again in half an hour."
    (cd "$tmp" && grep "  $name\$" SHA256SUMS | sha256sum -c --quiet -) || die checksum "The download is damaged. Try again."
    tar -xzf "$tmp/$name" -C "$tmp"
  fi
  [ -x "$tmp/mailmux/mailmux" ] || die download "That file does not hold the server."
  # The newer installer knows best what the newer version needs.
  if grep -q -- '--unpacked)' "$tmp/mailmux/install.sh" 2> /dev/null; then
    trap - EXIT
    exec "$tmp/mailmux/install.sh" --unpacked "$tmp" "$requested" "$url"
  fi
else
  tmp=$unpacked
  trap 'rm -rf "$tmp"' EXIT
fi
new=$tmp/mailmux
to=$("$new/mailmux" version)

id mailmux > /dev/null 2>&1 || useradd --system --home-dir /var/lib/mailmux --shell /usr/sbin/nologin mailmux
install -d -m 750 -o root -g mailmux $conf

echo "== Database"
systemctl start postgresql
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

new_key=
if [ ! -s $conf/master.key ]; then
  new_key=1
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

# What an update needs to go back: the old programs and, before the database
# changes, a copy of it.
if [ -z "$fresh" ] && [ -x /usr/local/bin/mailmux ]; then
  has=$(sql -d mailmux -c "SELECT to_regclass('_sqlx_migrations')")
  if [ -n "$has" ]; then has=$(sql -d mailmux -c "SELECT coalesce(max(version), 0) FROM _sqlx_migrations"); fi
  copy=
  if [ "${has:-0}" -gt 0 ] && [ "$("$new/mailmux" schema-version)" != "$has" ]; then
    copy=1
    why=
    if ! grep -qE '^MAILMUX_DATABASE_URL=.*/mailmux\?host=/run/postgresql' $conf/mailmux.env; then
      why=database
    else
      # An older copy goes first.
      sql -c "DROP DATABASE IF EXISTS mailmux_before" -c "DROP DATABASE IF EXISTS mailmux_failed"
      size=$(sql -c "SELECT pg_database_size('mailmux') / 1048576")
      free=$(df -Pm "$(sql -c 'SHOW data_directory')" | awk 'NR == 2 { print $4 }')
      if [ "$free" -lt $((size + size / 4 + 512)) ]; then why=space; fi
    fi
    if [ -n "$why" ]; then
      copy=
      [ -z "$requested" ] || die $why "This update changes the database, and there is no room for a copy to go back to, or it is on another machine. Nothing was changed."
      echo "Note: no copy of the database is made ($why). Going back means restoring a backup."
    fi
  fi
  rm -rf $state/previous $state/previous.new
  mkdir -p $state/previous.new
  cp /usr/local/bin/mailmux $state/previous.new/mailmux
  cp /usr/local/bin/mailmux-update $state/previous.new/install.sh
  cp -R /usr/share/mailmux/web $state/previous.new/web
  cp /etc/systemd/system/mailmux.service $state/previous.new/
  if [ -f /etc/systemd/system/mailmux-update.path ]; then
    cp /etc/systemd/system/mailmux-update.{path,service} $state/previous.new/
    cp /etc/tmpfiles.d/mailmux.conf $state/previous.new/mailmux-tmpfiles.conf
  fi
  echo "$from" > $state/previous.new/version
  systemctl stop mailmux 2> /dev/null || true
  if [ -n "$copy" ]; then
    echo "== A copy of the database"
    status running copy
    no_connections mailmux
    if ! sql -c "CREATE DATABASE mailmux_before TEMPLATE mailmux OWNER mailmux STRATEGY file_copy"; then
      sql -c "DROP DATABASE IF EXISTS mailmux_before" || true
      rm -rf $state/previous.new
      systemctl start mailmux
      die copy "The database could not be copied. Mailmux $from runs on."
    fi
    touch $state/previous.new/database
  fi
  # Without a copy the old version could not read the database any more.
  if [ -z "${why:-}" ]; then mv $state/previous.new $state/previous; else rm -rf $state/previous.new; fi
fi

status running install
systemctl stop mailmux 2> /dev/null || true
put_files "$new"
systemctl enable -q postgresql mailmux
status running start
systemctl start mailmux

echo "== Waiting for the server"
if ! wait_ready; then
  journalctl -u mailmux -n 30 --no-pager >&2
  if [ -f $state/previous/version ]; then
    echo "== Mailmux $to did not start: back to $from" >&2
    if go_back; then
      status rolled_back not_started
      echo "Mailmux $from is running again. The messages of $to are above." >&2
      exit 1
    fi
  fi
  die not_started "The server did not start; its last messages are above."
fi
status "done" update
port=$(listen_port)
echo
echo "Mailmux $(installed) is running on port ${port:-8080}."
if [ -f $state/previous/version ]; then
  echo "To go back to $(cat $state/previous/version) within a week: mailmux-update --rollback"
fi
if [ -n "$new_key" ]; then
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
