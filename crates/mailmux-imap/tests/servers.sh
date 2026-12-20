#!/usr/bin/env bash
# Start/stop the IMAP/SMTP test servers used by tests/integration.rs.
#
#   crates/mailmux-imap/tests/servers.sh start   # GreenMail + Dovecot in Docker
#   cargo test -p mailmux-imap -- --ignored --test-threads=4
#   crates/mailmux-imap/tests/servers.sh stop
#
# Ports (host): GreenMail IMAP 3143, SMTP 3025, POP3 3110; Dovecot IMAP 31143
# (STARTTLS available), IMAPS 31993 (self-signed cert, used for the TOFU test),
# POP3 31110 (STLS available), POP3S 31995.
# Images default to the mirror.gcr.io copies of the Docker Hub images (Docker Hub
# rate-limits anonymous pulls); override with GREENMAIL_IMAGE / DOVECOT_IMAGE.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
GREENMAIL_IMAGE="${GREENMAIL_IMAGE:-mirror.gcr.io/greenmail/standalone:2.1.2}"
DOVECOT_IMAGE="${DOVECOT_IMAGE:-mirror.gcr.io/dovecot/dovecot:latest}"

wait_port() {
  local port=$1
  for _ in $(seq 1 60); do
    if (exec 3<>/dev/tcp/127.0.0.1/"$port") 2>/dev/null; then exec 3>&- 3<&-; return 0; fi
    sleep 1
  done
  echo "port $port did not open" >&2; return 1
}

case "${1:-}" in
  start)
    docker rm -f mm-imap-greenmail mm-imap-dovecot >/dev/null 2>&1 || true
    docker run -d --name mm-imap-greenmail \
      -e GREENMAIL_OPTS='-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.auth.disabled' \
      -p 3143:3143 -p 3025:3025 -p 3110:3110 "$GREENMAIL_IMAGE" >/dev/null
    # Dovecot: static passdb (any user, password "pass"); IPv4 listeners; cleartext auth for tests.
    docker run -d --name mm-imap-dovecot -e USER_PASSWORD=pass \
      -v "$here/dovecot/zz-test.conf:/etc/dovecot/conf.d/zz-test.conf:ro" \
      -p 31143:31143 -p 31993:31993 -p 31110:31110 -p 31995:31995 "$DOVECOT_IMAGE" >/dev/null
    wait_port 3143; wait_port 3025; wait_port 3110; wait_port 31143; wait_port 31993; wait_port 31110; wait_port 31995
    sleep 2
    echo "test servers up"
    ;;
  stop)
    docker rm -f mm-imap-greenmail mm-imap-dovecot >/dev/null 2>&1 || true
    echo "test servers stopped"
    ;;
  status)
    docker ps --filter name=mm-imap- --format '{{.Names}}\t{{.Status}}'
    ;;
  *)
    echo "usage: $0 start|stop|status" >&2; exit 2;;
esac
