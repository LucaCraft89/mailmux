---
title: 'Android mail app for your own server'
description: 'Install the native Mailmux app for Android from an APK and connect it to your own server, with notifications that do not need Google.'
---

# Android

Android 7 or newer.

## Install

1. Open [the newest release](https://github.com/LucaCraft89/mailmux/releases) on
   the phone and download the file for it:

   | File ends in | For |
   | --- | --- |
   | `android-arm64-v8a.apk` | Nearly every phone since 2017. Take this one |
   | `android-armeabi-v7a.apk` | Older and very cheap phones |
   | `android-x86_64.apk` | Emulators, Chromebooks |

2. Open the file. Android asks whether your browser may install apps: allow it for
   this once.
3. Open Mailmux and enter the address of your server, then your sign-in.

<Shot phone src="phone-inbox.webp" dark="phone-inbox-dark.webp" alt="The unified inbox on a phone" caption="Every account in one inbox. The small dot on a picture shows which one." />
<Shot phone src="phone-mail.webp" dark="phone-mail-dark.webp" alt="A message with an event" caption="Events in a mail go to your calendar with one tap." />

## Notifications

Android apps usually get theirs through Google. Mailmux uses
[UnifiedPush](https://unifiedpush.org) instead: a small app of your choice keeps
one connection for all apps that need it. Notifications show the sender, the subject and
the first line, with buttons to archive or star right there. [Set it up with ntfy](./ntfy) in about
five minutes.

## Updates

[Obtainium](https://obtainium.imranr.dev) installs apps straight from their
releases and tells you about new ones. Add
`https://github.com/LucaCraft89/mailmux`, and turn on *Include prereleases* as
long as Mailmux is in beta.

Without it, **Update the app** in the menu of Mailmux downloads the new file. Install it over
the old one: your sign-in stays.

::: warning From 0.1.0-beta.2 or older
Since 0.1.0-beta.3 the app is called `com.lucacraft89.mailmux`, and Android takes it for
another app. Uninstall the old one, install the new one, sign in and turn on
notifications again. Your mail is on the server and stays; only letters written offline
and not sent yet are lost. In Obtainium, remove Mailmux and add it again.
:::

## Good to know

- Swiping a conversation archives or deletes it. **Settings, Customize** changes
  what each side does.
- The back gesture closes the conversation, then the app.
