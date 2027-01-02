---
title: 'The unified inbox'
description: 'One inbox for all mail accounts: tabs, snooze, reminders, groups of accounts, swipes and keyboard shortcuts.'
---

# The inbox

The **unified inbox** shows the mail of all your accounts, newest first. A small
coloured dot on the sender's picture shows the account.

<Shot src="desktop-light.webp" dark="desktop-dark.webp" alt="The unified inbox and an open conversation" />

- **Tabs** sort new mail: Primary, Promotions, Social, Updates and Forums. Make
  [your own](./organise#tabs), or turn them off in Settings.
- The **round button** at the right of the search bar switches between all accounts,
  one of them, a single alias or a group. It applies to every folder and to search.
- Messages that belong together are **one conversation**, even across accounts.

## Handle mail

| | Phone | Computer |
| --- | --- | --- |
| Archive, delete | Swipe left or right | Buttons in the row, or `e` and `#` |
| Next tab | A swipe that is set to *Nothing* in Settings, Swipes and buttons | Click the tab |
| Several at once | Tap the pictures, then the bar at the top | Tick them, or `x` |
| File it | *Move to…* in the three dots | Drag the row onto a folder, label or tab |
| Star | The star | The star, or `s` |
| Everything else | The three dots | The three dots, or the right mouse button |

Every action shows **Undo** for a moment. It puts each message back where it was.

To go through mail one by one, choose in **Settings, Reading** that archiving or deleting opens
the next conversation instead of the list.

The button with three lines above a list leaves only **unread** conversations. The two arrows
beside it put the **oldest** first, and the double tick marks everything in the list as read.

To clean up a lot at once, open a folder or search, such as `from:shop older_than:1y`, tick
one row, and choose **Select all** in the three dots of the bar. **Select everything** then
takes in what the list has not loaded yet, up to 10,000 conversations.

## Later

- **Snooze** takes a conversation out of the inbox and brings it back on time, with a
  notice.
- **Mute** keeps a busy conversation out of the inbox for good, unless you unmute it.
- **Remind me**, when you write: if nobody has answered after some days, the message
  comes up again.

## Attachments

PDF, pictures, Office and text files open in Mailmux, without a download. So do mails that are
attached to a mail, with their own attachments. Files that Outlook hides in a `winmail.dat` show as what
they are. Search finds
the words in them, and in [scans](../install/extras#search-in-scans) if the server is
set up for it.

**Files** in the navigation lists what is attached to all your mail, the newest
first. Pick a kind, such as pictures or PDF, or search as you do for mail:
`from:anna invoice`. The menu of a file leads to its conversation; in the grid of
pictures a long press does.

## Print or save as PDF

**Print** in the menu under a message (three dots), in the browser and on Android. The print window
also saves it as a PDF.

## Read aloud

The menu under a message (three dots) has **Read aloud**. It reads what the sender wrote,
without the older mail below, in the language of the mail if your device has a voice for
it. A bar above the text pauses, goes back a bit or skips ahead. Reading ends when you
leave the message.

Mailmux only uses voices that are on your device, so the text goes nowhere:

- **Android**: install voices under Settings → Accessibility → Text-to-speech output.
- **Windows**: Settings → Time & language → Speech.
- **Linux**: install Speech Dispatcher with a voice, such as
  `sudo apt install speech-dispatcher espeak-ng`.
- **Browser**: the voices of the system. Voices that the browser fetches from the internet
  are left out.

## Keyboard

| | |
| --- | --- |
| `j`, `k` | Next, previous conversation |
| `x` | Select |
| `e`, `#`, `!` | Archive, delete, spam |
| `s`, `b`, `m` | Star, snooze, mute |
| `c` | Write |
| `u` | Look for new mail |
| `/` | Search |
| `Ctrl F` | Find in the open conversation |
| `?` | All of them |
| `Esc` | Back |
