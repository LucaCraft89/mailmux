#!/bin/sh
# Starts the app on a screen that nobody sees and fails unless it still runs
# and has drawn its window after a while.
#   smoke.sh picture.png command [arguments]
set -eu
if [ -z "${MAILMUX_SMOKE:-}" ]; then
  MAILMUX_SMOKE=1 HOME=$(mktemp -d) LIBGL_ALWAYS_SOFTWARE=1 \
    exec xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- "$0" "$@"
fi
picture=$1
shift
"$@" &
app=$!
trap 'kill $app 2> /dev/null || true' EXIT
window=$(timeout 60 xdotool search --sync --name '^Mailmux$' | tail -1)
# Without a window `import` would wait for a click, and the job with it.
if [ -z "$window" ]; then
  echo "no window after a minute; still running: $(kill -0 $app 2> /dev/null && echo yes || echo no)" >&2
  timeout 20 import -window root "$picture" || true
  exit 1
fi
sleep 10
import -window "$window" "$picture"
kill -0 $app
colours=$(identify -format %k "$picture")
echo "window drawn with $colours colours"
[ "$colours" -gt 50 ]
