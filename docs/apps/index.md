---
title: 'Native apps for Android, Linux and Windows'
description: 'Download the Mailmux apps: APK for Android, AppImage and .deb for Linux, ZIP for Windows, and a web app for iPhone and iPad.'
---

# The apps

| | |
| --- | --- |
| [Android](./android) | An APK, with [notifications](./android#notifications) of its own or through [ntfy](./ntfy) |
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

Or choose **Sign in with the browser** after the first step. The page of your server opens
in your browser; sign in there as you always do, also with a passkey or
[single sign-on](../admin/sso), press **Continue**, and the app is signed in. The server
must be 0.1.0-beta.2 or newer.

## Updates

Your server looks for new versions once a day. When there is a newer app, **Update the app**
appears in the menu and downloads the file for this device. In the browser there is nothing
to do: the server brings the app.

## Without a connection

The Android, Linux and Windows apps keep the newest conversations on the device,
and everything you opened. What you archive, delete or write without a connection
is sent later. Signing out removes all of it. **Settings, This device** turns it off.

The app keeps trying to reach the server by itself, and tries at once when you come back to it.
If something takes long to load, the page says what it waits for: *no answer yet* means that the
server has not answered the request named there.
