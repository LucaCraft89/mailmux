---
title: 'Windows mail client'
description: 'Install the native Mailmux app on Windows 10 and 11 and connect it to your own server.'
---

# Windows

Windows 10 or 11, 64 bit.

1. Download `mailmux-…-windows-x64.zip` from
   [the newest release](https://github.com/LucaCraft89/mailmux/releases).
2. Right-click it, **Extract All**, for instance to `C:\Users\you\Apps`.
3. Start `mailmux.exe` in the folder `Mailmux`. Right-click it for a shortcut on the
   desktop or in the Start menu.

Windows warns the first time, because the program is not signed with a paid
certificate: **More info, Run anyway**. The file `SHA256SUMS` of the release tells you
whether your download is the right one:

```powershell
Get-FileHash .\mailmux-*-windows-x64.zip
```

To update, choose **Update the app** in the menu when it appears, and replace the folder. Your sign-in stays.

Formatted mail is drawn with WebView2, which Windows 11 and current Windows 10 have.

::: info The youngest of the apps
It is built and started automatically with every change, but few people have
used it so far. Tell us what is wrong:
[open an issue](https://github.com/LucaCraft89/mailmux/issues).
:::

## Notifications

The app notifies you of new mail while it runs; *Settings* → *Notifications* turns
that off. Two switches beside it:

- **Keep running when the window is closed**: notices keep coming. The icon beside the
  clock brings the window back, and its menu ends the app.
- **Start with the computer**: in the background, without a window.

A notice shows the sender, the subject and the first line, with buttons to archive the mail or
mark it read, and a click opens it. If others can see your screen, turn off **Sender and subject
in notifications**. Notices follow your [quiet hours](./ntfy#when-not-to-be-disturbed), and while the app does not run there
are none.
