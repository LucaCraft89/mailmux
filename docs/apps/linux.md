---
title: 'Linux mail client: AppImage and .deb'
description: 'Install the native Mailmux app on Linux as an AppImage or a .deb package, for x86-64 and ARM.'
---

# Linux

For x86-64 and ARM (64 bit), such as a Raspberry Pi 4 or 5 with a desktop.

## AppImage

One file that runs on most distributions from 2022 or later (Ubuntu 22.04, Debian 12,
Fedora 36, Arch ...):

1. Download `mailmux-…-linux-x86_64.AppImage` from
   [the newest release](https://github.com/LucaCraft89/mailmux/releases).
2. Make it executable and start it:

   ```bash
   chmod +x mailmux-*-linux-x86_64.AppImage && ./mailmux-*-linux-x86_64.AppImage
   ```

[Gear Lever](https://flathub.org/apps/it.mijorus.gearlever) or
[AppImageLauncher](https://github.com/TheAssassin/AppImageLauncher) put it into
your menu.

If it says something about FUSE, install `fuse2` (Arch), `libfuse2t64` (Ubuntu
24.04) or `libfuse2` (older), or start it with `--appimage-extract-and-run`.

## Debian and Ubuntu

```bash
sudo apt install ./mailmux-*-linux-amd64.deb
```

Mailmux is then in the menu. On ARM the file ends in `arm64.deb`.

<Shot src="linux.webp" alt="Mailmux on Linux" />

## What it uses

| | |
| --- | --- |
| WebKitGTK (`libwebkit2gtk-4.1-0`) | Draws formatted mail. Most desktops have it. Without it you see the text of a mail, and a hint |
| The keyring (GNOME Keyring, KWallet) | Keeps your sign-in. Without one it is in a file that only you can read |

## Notifications

The app updates live while it is open; there are no notices while it is closed. If
you want those, [install the web app](./web#install-it) from a browser as well.
