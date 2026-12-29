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

## Updates

**Update the app** appears in the menu when there is a newer version, and downloads the same
kind of file. Put a new AppImage in place of the old one; install a new package like the first.
Your sign-in stays.

## What it uses

| | |
| --- | --- |
| WebKitGTK (`libwebkit2gtk-4.1-0`) | Draws formatted mail. Most desktops have it. Without it you see the text of a mail, and a hint |
| The keyring (GNOME Keyring, KWallet) | Keeps your sign-in. Without one it is in a file that only you can read |

## Mailmux as your mail app

The `.deb` package, and an AppImage that is in your menu, can open email addresses from web
pages: choose Mailmux under *Default applications, Mail* in your desktop's settings, or

```bash
xdg-settings set default-url-scheme-handler mailto io.github.lucacraft89.mailmux.desktop
```

## Notifications

The app notifies you of new mail while it runs; *Settings* → *Notifications* turns
that off. Two switches beside it:

- **Keep running when the window is closed**: notices keep coming. Start Mailmux again, or
  click a notice, to get the window back; Ctrl+Q ends the app.
- **Start with the computer**: in the background, without a window.

A notice shows the sender, the subject and the first line, with buttons to archive the mail or
mark it read, and a click opens it. If others can see your screen, turn off **Sender and subject
in notifications**. Notices follow your [quiet hours](./ntfy#when-not-to-be-disturbed), and while the app does not run there
are none.
