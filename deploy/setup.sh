#!/bin/sh
# First-time setup for the Docker Compose deployment.
#   deploy/setup.sh https://mail.example.org
# Creates secrets/ (database passwords, master key) and .env, then builds the
# image, or takes the ready-made one in MAILMUX_IMAGE.
# Never overwrites an existing secret: losing the master key means
# re-authenticating every account.
set -eu
cd "$(dirname "$0")/.."

url=${1:-}
case "$url" in
  https://*|http://localhost*|http://127.0.0.1*) ;;
  *) echo "usage: $0 https://your-mailmux-host" >&2; exit 2 ;;
esac

umask 077
mkdir -p secrets
chmod 700 secrets
rand() { head -c 32 /dev/urandom | base64 | tr -d '/+=\n'; }
for f in pg_superuser_password mailmux_db_password; do
  [ -s "secrets/$f" ] || rand > "secrets/$f"
done

if [ -f .env ]; then
  echo ".env exists, leaving it as is"
else
  printf 'MAILMUX_PUBLIC_URL=%s\n# Interface the server port listens on. Keep 127.0.0.1 unless your\n# reverse proxy runs on another machine.\nMAILMUX_BIND=127.0.0.1\nMAILMUX_TRUSTED_PROXIES=\n' "$url" > .env
  if [ -n "${MAILMUX_IMAGE:-}" ]; then
    printf 'MAILMUX_IMAGE=%s\n' "$MAILMUX_IMAGE" >> .env
  fi
fi

image=${MAILMUX_IMAGE:-$(sed -n 's/^MAILMUX_IMAGE=//p' .env)}
if [ -z "$image" ]; then
  image=mailmux:local
  docker compose build mailmux
elif ! docker image inspect "$image" > /dev/null 2>&1; then
  docker pull "$image"
fi

if [ -s secrets/mailmux_master_key ]; then
  echo "secrets/mailmux_master_key exists, keeping it"
else
  docker run --rm "$image" gen-key > secrets/mailmux_master_key
  echo
  echo "The master key is in secrets/mailmux_master_key. Copy it somewhere OFF this"
  echo "machine now (password manager, paper). Without it, a restored backup cannot"
  echo "decrypt stored credentials or attachments."
fi

# The containers run as unprivileged users and read these through bind
# mounts; the 700 directory keeps other host users out.
chmod 644 secrets/*
echo
echo "Done. Start with: docker compose up -d"
