---
title: 'Native apps for Android, Linux and Windows'
description: 'Download the Mailmux apps: APK for Android, AppImage and .deb for Linux, ZIP for Windows, and a web app for iPhone and iPad.'
---

# The apps

| | |
| --- | --- |
| [Android](./android) | An APK, with [notifications through ntfy](./ntfy) or another UnifiedPush app |
| [Linux](./linux) | An AppImage and a package for Debian and Ubuntu, for x86-64 and ARM |
| [Windows](./windows) | A folder in a zip file |
| [Web](./web) | At the address of your server. Can be installed, on iPhone and iPad too |

[**Download the newest version**](https://github.com/LucaCraft89/mailmux/releases)

The first three are native programs, not a browser with a web page in it. Every
list, button and menu is drawn by the app itself; only the inside of a formatted
mail uses the system's web engine, with scripts and network access off.

All of them look and work the same, and settings such as theme, layout and swipe
actions follow you from one to the next.

## Sign in

1. Enter the address of your server, such as `https://mail.example.org`.
2. Enter the address and password that you got from your admin.

Passkeys and single sign-on work in the web app; the others ask for the password
and the two-factor code.

## Without a connection

The Android, Linux and Windows apps keep the newest conversations on the device,
and everything you opened. What you archive, delete or write without a connection
is sent later. Signing out removes all of it. **Settings, Offline** turns it off.
