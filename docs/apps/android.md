---
title: 'Android mail app for your own server'
description: 'Install the native Mailmux app for Android from an APK and connect it to your own server, with notifications that need neither Google nor another app.'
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

**Settings, Notifications, Notifications on this device**, and allow them. That is all:
Mailmux keeps a connection to your server by itself, without Google and without another app.

Android then asks whether Mailmux may run in the background. Say yes, or notifications can be
late by a quarter of an hour and more while the phone lies still. If you said no, there is an
**Allow** button in the same place.

Notifications show the sender, the subject and the first line, with buttons to reply, archive
or star right there. If others can see your screen, turn off **Sender and subject in notifications**.

While this is on, Android shows a quiet notice, *Waiting for new mail*. It has to, for every
app that stays connected. To hide it, hold it down and turn off *Connection to your server*;
new mail still arrives.

::: warning Xiaomi, Redmi and POCO
These phones stop apps that are not on a list of their own. Tap **Allow autostart** below the
switch and turn on Mailmux there. Some other makers have such a list too;
[dontkillmyapp.com](https://dontkillmyapp.com) shows where.
:::

### Or through ntfy

If you already use [ntfy](./ntfy) or another app for [UnifiedPush](https://unifiedpush.org),
Mailmux asks which of the two should deliver. One app then keeps one connection for all apps,
which saves a little battery. **Change**, below the switch, takes you from one to the other.

### They do not come

| | |
| --- | --- |
| *Update your Mailmux server first* | This needs a server from 0.1.0-beta.6 on |
| The quiet notice says *Your server cannot be reached* | The phone cannot open your server's address where it is now, for instance a home address on mobile data |
| They come late | **Allow** below the switch, and autostart |
| They come when the app opens | A proxy that holds answers back: turn off its [buffering](../install/proxy) |

To see where the time goes, look at the [server's log](../admin/monitoring) after a late one:

| The log says | Where the time went |
| --- | --- |
| `notification about new mail secs_since_sent=240` | The mail came late, or Mailmux heard of it late: see the page of your provider under [accounts](../accounts/) |
| `a notification waited for its phone to connect waited_secs=240` | The phone was not connected: **Allow** and autostart, as above |
| Neither, or small numbers | The phone had it in time, and showed it late |

## On the home screen

**Settings, This device, Inbox on the home screen** adds a widget with your newest mail: the
same conversations as at the top of your inbox, from all accounts. Tap one to open it, or the
pencil to write. Some home screens do not let apps add widgets; there, hold down an empty
spot, choose **Widgets** and look for Mailmux.

It follows the colours of your phone, and changes when a notification comes, while you use
the app, and otherwise every half hour.

Hold down the icon of Mailmux to write a new message, search or see what you starred.

## Mailmux as your mail app

Tap an email address on a web page or in another app, and Android offers Mailmux. Choose
**Always** to keep it. If another app opens at once: in Android's settings, **Apps**, that
app, **Open by default**, clear it, and tap the address again.

**Share** in any app also lists Mailmux: photos and files become attachments of a new message
(up to 25 MB each), text becomes its body.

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

- Swiping a conversation archives or deletes it. **Settings, Swipes and buttons** changes
  what each side does.
- The back gesture closes the conversation, then the app.
