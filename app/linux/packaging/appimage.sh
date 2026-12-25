#!/bin/sh
# Packs build/linux/<arch>/release/bundle as an AppImage.
#   app/linux/packaging/appimage.sh Mailmux-x86_64.AppImage
# Build on the oldest system it should run on: it uses the C library, GTK 3
# and WebKitGTK of the machine it runs on.
set -eu
out=$(realpath -m "$1")
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.lucacraft89.mailmux
tool=1.9.1
case $(uname -m) in
  x86_64) arch=x86_64 dir=x64 sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 ;;
  aarch64) arch=aarch64 dir=arm64 sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158 ;;
  *) echo "no AppImage for $(uname -m)" >&2; exit 1 ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
root=$tmp/AppDir
mkdir -p "$root/usr/share/icons/hicolor/512x512/apps" "$root/usr/share/applications"
cp -a "$here/../../build/linux/$dir/release/bundle/." "$root/usr/bin/"
# Small and not on every desktop.
cp -L "$(ldconfig -p | sed -n 's/.*libsecret-1\.so\.0 .*=> //p' | head -1)" "$root/usr/bin/lib/"
cp "$here/$id.desktop" "$root/usr/share/applications/"
cp "$here/$id.png" "$root/usr/share/icons/hicolor/512x512/apps/"
ln -s "usr/share/applications/$id.desktop" "$root/$id.desktop"
ln -s "usr/share/icons/hicolor/512x512/apps/$id.png" "$root/$id.png"
ln -s "$id.png" "$root/.DirIcon"
ln -s usr/bin/mailmux "$root/AppRun"

curl -fsSL -o "$tmp/tool" "https://github.com/AppImage/appimagetool/releases/download/$tool/appimagetool-$arch.AppImage"
echo "$sum  $tmp/tool" | sha256sum -c - > /dev/null
chmod +x "$tmp/tool"
# Without FUSE, as in containers.
ARCH=$arch APPIMAGE_EXTRACT_AND_RUN=1 "$tmp/tool" --no-appstream "$root" "$out"
