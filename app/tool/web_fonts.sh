#!/bin/sh
# Puts the fonts for emoji and for scripts that Inter lacks (Chinese, Arabic,
# Hindi...) next to a built web app, which takes the ones it needs from there
# (web/flutter_bootstrap.js). By itself Flutter takes them from Google, which
# the server's content security policy does not allow.
#
# sh tool/web_fonts.sh [build/web]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-build/web}/assets/noto
sdk=$(dirname "$(readlink -f "$(command -v flutter)")")/cache/flutter_web_sdk
list=$sdk/lib/_engine/engine/font_fallback_data.dart

mkdir -p "$out"
cp "$here/LICENSE-Noto.txt" "$out/LICENSE.txt"
fonts=$(grep -oE "'noto[a-z0-9]+/v[0-9]+/[^']+\.(woff2|ttf|otf)'" "$list" | tr -d "'" | sort -u)
echo "$fonts" | OUT=$out xargs -P 8 -n 40 sh -c '
  for f in "$@"; do
    [ -s "$OUT/$f" ] || curl -fsS --retry 5 --retry-all-errors --create-dirs -o "$OUT/$f" "https://fonts.gstatic.com/s/$f"
  done' sh

# A new Flutter may keep its list in another way: better no build than one
# without emoji.
n=$(find "$out" -name '*.woff2' | wc -l)
[ "$n" -gt 500 ] || { echo "only $n fonts found" >&2; exit 1; }
echo "$n fonts in $out"
