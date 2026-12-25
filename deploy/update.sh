#!/bin/sh
# Updates Mailmux with Docker Compose. The server makes a backup by itself
# before it changes the database.
set -eu
cd "$(dirname "$0")/.."
git pull --ff-only
if grep -q '^MAILMUX_IMAGE=.' .env; then
  docker compose pull
else
  docker compose pull --ignore-buildable
  docker compose build
fi
docker compose up -d --remove-orphans
docker image prune -f > /dev/null
docker compose exec -T mailmux mailmux version
