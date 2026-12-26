#!/bin/bash
# Checks updating and going back on this machine, where deploy/install.sh has
# just installed Mailmux from the file given. For CI: it breaks the server on
# purpose.
set -euo pipefail
good=$1
work=$(mktemp -d)
state=/var/lib/mailmux-update
sql() { (cd / && sudo -u postgres psql -qAt -v ON_ERROR_STOP=1 "$@"); }
status() { grep -o "\"$1\":\"[^\"]*\"" $state/status.json | cut -d'"' -f4; }
is() { [ "$1" = "$2" ] || { echo "expected '$2', got '$1'"; cat $state/status.json; exit 1; }; echo "ok: $3"; }
alive() { [[ $(curl -fsS localhost:8080/api/v1/setup) == *needs_setup* ]]; }
version=$(mailmux version)

# A version with a newer database that destroys it and does not start.
broken() { # version, what `serve` does
  rm -rf "$work/mailmux"
  tar -xzf "$good" -C "$work"
  cat > "$work/mailmux/mailmux" <<S
#!/bin/bash
case "\${1:-}" in
  version) echo $1 ;;
  schema-version) echo 99999 ;;
  *) $2 ;;
esac
S
  tar -czf "$work/$1.tar.gz" -C "$work" mailmux
}

sql -d mailmux -c "CREATE TABLE keepsake (x int)" -c "INSERT INTO keepsake VALUES (7)" -c "ALTER TABLE keepsake OWNER TO mailmux"
broken 99.0.0 "psql 'postgres://mailmux@localhost/mailmux?host=/run/postgresql' -c 'DROP TABLE keepsake'; exit 1"
if sudo MAILMUX_TARBALL="$work/99.0.0.tar.gz" mailmux-update; then echo "The broken version was accepted"; exit 1; fi
is "$(status status)" rolled_back "a version that does not start goes back"
is "$(mailmux version)" "$version" "the old program runs"
is "$(sql -d mailmux -c 'SELECT x FROM keepsake')" 7 "the database is as before"
is "$(sql -c "SELECT count(*) FROM pg_database WHERE datname LIKE 'mailmux_%'")" 0 "no copy is left"
alive

# One that starts, changes the database, and is not liked.
broken 99.0.1 "psql 'postgres://mailmux@localhost/mailmux?host=/run/postgresql' -c 'UPDATE keepsake SET x = 8'; exec /opt/mailmux-real \"\$@\""
sudo install -m 755 /usr/local/bin/mailmux /opt/mailmux-real
sudo MAILMUX_TARBALL="$work/99.0.1.tar.gz" mailmux-update
is "$(status status)" "done" "the update is in"
is "$(mailmux version)" 99.0.1 "the new program runs"
is "$(sql -d mailmux -c 'SELECT x FROM keepsake')" 8 "with the changed database"

# Going back as the server asks for it: one word, and root does the rest.
ask() {
  sudo -u mailmux sh -c "echo $1 > /run/mailmux-update/new && mv /run/mailmux-update/new /run/mailmux-update/request"
  for _ in $(seq 90); do
    sleep 1
    if ! sudo test -e /run/mailmux-update/request && ! systemctl -q is-active mailmux-update.service &&
      [ "$(systemctl show -P ActiveState mailmux-update.service)" != activating ]; then return; fi
  done
  echo "The request was not taken"
  journalctl -u mailmux-update -n 40 --no-pager
  exit 1
}
ask rollback
is "$(status status) $(status step)" "done rollback" "the server may ask to go back"
is "$(mailmux version)" "$version" "the old program runs"
is "$(sql -d mailmux -c 'SELECT x FROM keepsake')" 7 "with the old database"
alive

# What is no word of ours does nothing, and a link is not followed.
before=$(cat $state/status.json)
ask nonsense
sudo -u mailmux ln -s /etc/shadow /run/mailmux-update/request
sleep 3
is "$(cat $state/status.json)" "$before" "nothing else is taken"
if sudo test -e /run/mailmux-update/request; then echo "The link is still there"; exit 1; fi
sudo grep -q root /etc/shadow

# The sandboxed server itself can leave a request.
sudo nsenter -t "$(systemctl show -P MainPID mailmux)" -m -- sudo -u mailmux test -w /run/mailmux-update
echo "ok: the server may write there"

sql -d mailmux -c "DROP TABLE keepsake"
sudo rm -rf "$work" /opt/mailmux-real
alive
