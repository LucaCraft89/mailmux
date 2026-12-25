# Changelog

## 0.1.0-beta.2

- The apps for Android, Linux and Windows can sign in through the browser, with a passkey or
  single sign-on
- The Linux and Windows apps notify you of new mail, can keep running when their window is
  closed, and can start with the computer. Starting the app twice shows the one that runs
- **Files**: everything attached to your mail in one list, by kind, with search
- **Read aloud** in the menu of a message, with a voice of your device
- Read receipts: ask for one when you write, and decide for each mail whether to send one
- Exchange servers of your own (EWS, experimental)
- Theme colour of the device: the wallpaper on Android, the accent colour on Linux and Windows
- Outlook calendars: invitations and bookings from mail can go there
- Outlook: folders can be made, renamed and deleted, and Trash and Spam emptied
- Adding a Gmail or Outlook.com account offers the sign-in in the browser, and links to its guide
- Google sign-in is set up by uploading the JSON file that Google offers
- Administration has one page for all OAuth clients: Google, Microsoft and single sign-on. New
  guide for single sign-on with Authentik
- The line under the sender opens the details of a message: everybody it names, with buttons to
  copy their addresses, which server sent and signed it, and whether it came encrypted
- Mail on a phone takes the whole width and fits the screen; wide mail is no longer cut off and
  short mail no longer leaves an empty page below it. *Show wide*, in the menu of a message and
  in the settings, shows it as a computer does
- The whole subject stands above a conversation on a phone
- **Copy code** in the list and in the message, for mail with a code to sign in
- Gmail's addresses under *Send mail as* can be written from without setting them up, with their
  names; so can the identities of a JMAP server
- **Calendar** also stands under *Accounts*, and says which one is connected
- Bounces name their parts, and pictures that show in the mail are not listed again below it
- No light bar at the bottom of the dark app on some Android phones
- IMAP, POP3 and SMTP servers that only know older encryption work (`HandshakeFailure` before)
- Contacts can be saved back to your CardDAV server
- Forwarded mail keeps its badge when Google, Microsoft or Fastmail vouch for it (ARC)
- The mouse wheel scrolls settings and other pages from beside their column too
- Android asks which app delivers notifications when there are several
- The installer without Docker says when another program uses its port, instead of taking it
  for Mailmux; `MAILMUX_PORT` picks another one

## 0.1.0-beta.1

The first public beta.

**Before you start:** this is a beta. Your mail stays at your providers, but keep
[backups](https://lucacraft89.github.io/mailmux/admin/backups) of the server and of its
master key. Please report what does not work in an
[issue](https://github.com/LucaCraft89/mailmux/issues).

**Install the server** with Docker, on Proxmox or straight on Debian and Ubuntu:
[guide](https://lucacraft89.github.io/mailmux/install/).

**Install an app:**

| | File |
| --- | --- |
| Android phone | `mailmux-…-android-arm64-v8a.apk`, and [set up notifications](https://lucacraft89.github.io/mailmux/apps/ntfy) |
| Linux | `.AppImage`, or `.deb` for Debian and Ubuntu |
| Windows | `.zip`, unpack it anywhere |
| iPhone, iPad, anything else | the address of your server in the browser |

What is in it:

- One inbox for Gmail, Outlook, IMAP, POP3 and JMAP accounts, and Proton through its Bridge
- Search with Gmail's operators, in attachments, and by meaning
- Rules, labels, tabs, snooze, reminders, scheduled send, undo send, automatic replies
- Warnings about faked senders, links and files; signatures of S/MIME and OpenPGP; tracker blocking
- Calendar through CalDAV and Google, contacts through CardDAV
- Notifications through UnifiedPush and Web Push
- Optional AI on your own server or at a provider, and MCP for assistants
- Several users, two-factor login, passkeys, single sign-on, encrypted backups

Not tested much yet: Windows, Safari, very old Android versions, and Microsoft 365 accounts
of companies.
