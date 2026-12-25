#!/bin/sh
# Packs build/linux/<arch>/release/bundle as a Debian package.
#   app/linux/packaging/deb.sh 0.1.0 mailmux.deb
set -eu
# A pre-release sorts before the release: 0.1.0~beta.1 < 0.1.0
version=$(echo "$1" | sed 's/-/~/')
out=$(realpath -m "$2")
here=$(cd "$(dirname "$0")" && pwd)
id=io.github.lucacraft89.mailmux
arch=$(dpkg --print-architecture)
dir=$([ "$arch" = arm64 ] && echo arm64 || echo x64)

root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
chmod 755 "$root"
mkdir -p "$root/DEBIAN" "$root/opt" "$root/usr/bin" "$root/usr/share/applications" \
  "$root/usr/share/icons/hicolor/512x512/apps"
cp -a "$here/../../build/linux/$dir/release/bundle" "$root/opt/mailmux"
ln -s /opt/mailmux/mailmux "$root/usr/bin/mailmux"
cp "$here/$id.desktop" "$root/usr/share/applications/"
cp "$here/$id.png" "$root/usr/share/icons/hicolor/512x512/apps/"
cat > "$root/DEBIAN/control" <<EOF
Package: mailmux
Version: $version
Architecture: $arch
Maintainer: LucaCraft89 <LucaCraft89@users.noreply.github.com>
Installed-Size: $(du -sk "$root/opt" | cut -f1)
Depends: libgtk-3-0 | libgtk-3-0t64, libsecret-1-0, libstdc++6
Recommends: libwebkit2gtk-4.1-0 | libwebkit2gtk-4.0-37
Section: mail
Priority: optional
Homepage: https://github.com/LucaCraft89/mailmux
Description: All your mailboxes in one, from your own server
 The Linux app of Mailmux, a self-hosted unified mail client. It needs a
 Mailmux server to sign in to.
EOF
dpkg-deb --root-owner-group --build "$root" "$out"
