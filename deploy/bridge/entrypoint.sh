#!/bin/sh
# `setup`: Bridge's prompt, to log in. `serve`: runs it for Mailmux.
set -eu
umask 077

# Bridge keeps the key of its settings in a password manager. The key that
# opens it lies next to it in the volume: protect that like a password.
if [ ! -f "$HOME/.password-store/.gpg-id" ]; then
    gpg --batch --quiet --passphrase '' --quick-gen-key mailmux-bridge default default never
    pass init mailmux-bridge >/dev/null
fi

bridge=/usr/lib/protonmail/bridge/proton-bridge
case "${1:-serve}" in
setup)
    exec "$bridge" --cli
    ;;
serve)
    # Bridge listens inside its own container only.
    socat TCP-LISTEN:2143,fork,reuseaddr TCP:127.0.0.1:1143 &
    socat TCP-LISTEN:2025,fork,reuseaddr TCP:127.0.0.1:1025 &
    exec "$bridge" --noninteractive
    ;;
*)
    echo "usage: setup | serve" >&2
    exit 2
    ;;
esac
