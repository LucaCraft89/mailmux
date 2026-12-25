#!/bin/sh
# Sets Mailmux up with Docker Compose.
#
#   deploy/setup.sh                            asks a few questions
#   deploy/setup.sh https://mail.example.org   asks nothing
#
# Makes secrets/ (database passwords, master key) and .env. Without questions
# it builds the image, or takes the ready-made one named in MAILMUX_IMAGE.
# An existing secret or .env is never changed: losing the master key means
# signing in to every account again.
set -eu
cd "$(dirname "$0")/.."
ready=ghcr.io/lucacraft89/mailmux:beta

say() { printf '%s\n' "$*"; }
ask() { # ask "Question" "default"
  printf '%s%s: ' "$1" "${2:+ [$2]}" >&2
  read -r answer || exit 1
  printf '%s' "${answer:-$2}"
}
yes() { case $(ask "$1 (y/n)" n) in [yYsS]*) true ;; *) false ;; esac; }

command -v docker > /dev/null || { say "Docker is missing: https://docs.docker.com/engine/install/" >&2; exit 1; }
docker compose version > /dev/null 2>&1 || { say "Docker's Compose plugin is missing: https://docs.docker.com/compose/install/" >&2; exit 1; }
docker info > /dev/null 2>&1 || { say "Docker does not answer. Is it running, and may you use it (sudo)?" >&2; exit 1; }

umask 077
mkdir -p secrets
chmod 700 secrets

url=${1:-}
image=${MAILMUX_IMAGE:-}
bind=127.0.0.1
profiles=
more=
if [ -f .env ]; then
  say ".env exists, leaving it as is. Edit it to change a setting."
elif [ -z "$url" ]; then
  say "Setting up Mailmux. Enter accepts what is in [brackets]."
  say
  say "How will people reach it?"
  say "  1  I have a reverse proxy already (NPM, NPMplus, Caddy, Traefik, nginx ...)"
  say "  2  Set up HTTPS for me: a domain name points to this machine, ports 80 and 443 are open"
  say "  3  Through a Cloudflare Tunnel, no open port"
  say "  4  Only on this computer, to try it out"
  way=$(ask "Your choice" 1)
  case $way in
    1 | 2 | 3) ;;
    4) url=http://localhost:8080 ;;
    *) say "Please answer 1, 2, 3 or 4." >&2; exit 2 ;;
  esac
  if [ "$way" != 4 ]; then
    url=$(ask "The address people will open, for example mail.example.org" "")
    url=https://$(printf %s "$url" | sed 's#^https*://##; s#/*$##' | tr 'A-Z' 'a-z')
  fi
  case $way in
    1)
      say
      say "Where does the proxy run?"
      say "  1  On this machine, or in Docker on this machine"
      say "  2  On another machine: port 8080 opens to your network"
      if [ "$(ask "Your choice" 1)" = 2 ]; then bind=0.0.0.0; fi
      ;;
    2) profiles=https ;;
    3)
      profiles=tunnel
      say
      say "In the Cloudflare dashboard make a tunnel of the type Cloudflared and add"
      say "a public hostname with the service  http://mailmux:8080"
      token=$(ask "The tunnel's token (eyJ...)" "")
      # The dashboard shows it inside a command.
      printf '%s\n' "${token##* }" > secrets/tunnel_token
      ;;
  esac
  say
  say "Extras. All of them can be turned on later too."
  variant=
  if yes "Find text in scans and photos"; then variant=-ocr; fi
  if yes "Check attachments for viruses with ClamAV (3 to 4 GB of memory)"; then
    profiles=$profiles,antivirus
    more="${more}MAILMUX_CLAMAV=clamav
"
  fi
  if yes "Search by meaning with a small language model (1 GB of memory)"; then
    profiles=$profiles,ai
    more="${more}MAILMUX_AI_URL=http://ollama:11434
"
  fi
  if yes "Proton Mail accounts"; then profiles=$profiles,proton; fi
  if [ -z "$image" ]; then
    image=$ready$variant
    say
    if yes "Build Mailmux on this machine instead of downloading it (slow, needs 10 GB)"; then
      image=
      if [ -n "$variant" ]; then more="${more}MAILMUX_VARIANT=ocr
"; fi
    fi
  fi
fi

if [ ! -f .env ]; then
  case $url in
    https://?*.?* | http://localhost* | http://127.0.0.1*) ;;
    *) say "usage: $0 https://your-mailmux-host" >&2; exit 2 ;;
  esac
  cat > .env <<EOF
# Mailmux settings. After a change: docker compose up -d
# All of them: https://lucacraft89.github.io/mailmux/admin/configuration

# The address people open.
MAILMUX_PUBLIC_URL=$url

# Where the server listens on this machine. 127.0.0.1: only programs on this
# machine reach it. 0.0.0.0: every machine in your network does.
MAILMUX_BIND=$bind
MAILMUX_PORT=8080

# Reverse proxies that may say who the visitor is: their addresses, or
# "private" for all in private networks.
MAILMUX_TRUSTED_PROXIES=private

# Extra parts to run: https, tunnel, antivirus, ai, proton (with commas).
COMPOSE_PROFILES=${profiles#,}
EOF
  if [ -n "$image" ]; then
    printf '\n# The ready-made image. "beta" is the newest version; a number stays there.\nMAILMUX_IMAGE=%s\n' "$image" >> .env
  fi
  if [ -n "$more" ]; then printf '\n%s' "$more" >> .env; fi
fi

rand() { head -c 32 /dev/urandom | base64 | tr -d '/+=\n'; }
for f in pg_superuser_password mailmux_db_password; do
  [ -s "secrets/$f" ] || rand > "secrets/$f"
done

image=${image:-$(sed -n 's/^MAILMUX_IMAGE=//p' .env)}
if [ -z "$image" ]; then
  image=mailmux:local
  docker compose build mailmux
elif ! docker image inspect "$image" > /dev/null 2>&1; then
  docker pull "$image"
fi

if [ -s secrets/mailmux_master_key ]; then
  say "secrets/mailmux_master_key exists, keeping it"
else
  docker run --rm "$image" gen-key > secrets/mailmux_master_key 2> /dev/null
  say
  say "This is the master key. Save it somewhere OFF this machine now, in a"
  say "password manager or on paper. A backup cannot be opened without it."
  say
  say "    $(cat secrets/mailmux_master_key)"
fi

# The containers run as unprivileged users and read these through bind
# mounts; the 700 directory keeps other users of this machine out.
chmod 644 secrets/*
say
say "Done. Start Mailmux with"
say
say "    docker compose up -d"
say
say "then open $(sed -n 's/^MAILMUX_PUBLIC_URL=//p' .env) and create the admin account."
