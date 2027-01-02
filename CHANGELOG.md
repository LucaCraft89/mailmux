# Changelog

## Unreleased

- **Notes on a conversation**: *Add a note* in its menu, for what you want to remember about it. Only
  you see it: it is never sent, and assistants cannot read it. The list shows which conversations
  have one, and `has:note` or `note:invoice` finds them. Rules that clean up leave them alone
- **Forward several conversations at once**: tick them and choose *Forward as attachment* in the bar's menu.
  Every message goes along whole, as an `.eml` file
- Typing an address: the field lost the keyboard whenever the suggestions came up or went away
- The preview while writing stretched a short message to the height of its box. It now has the colours
  that mail has when you open it
- `after:` and `before:` in rules and in what assistants look for count days by your clock, no longer by the
  server's, which put mail around midnight on the wrong day
- A mail forwarded as an attachment was encoded in a way the mail standards forbid, so some programs
  showed its text as garbage
- Screen readers: with more than one notice on the screen, the whole window was announced as one button
  without a name. What lies behind a composer in full size is no longer read out
- Attaching a file or saving something while the server's disk is full says so, instead of "internal error"
- On a full disk or quota, every try to store a message left half a file behind in the data folder

## 0.1.0-beta.9

- **Encrypted mail opens in Mailmux**: add your OpenPGP (PGP, GPG) private key, or make a new one,
  under Settings, your name, *Encrypted mail*. Subject, text, files and signature inside are shown
  like those of any other message. It stays out of search, of AI features and of your devices'
  storage
- **Write encrypted**: once you have a key, the composer has an *Encrypt* button. The recipients' keys
  are looked up, or added from a file. Subject, text and files are encrypted, and the message is signed
- **Signature keys that come with a message** can be accepted when none is published
- **Notifications per account or address**: Settings, Notifications, **Accounts and addresses**.
  Turn off an account or only one of its addresses, for all your devices
- **Notifications from this sender**, in the menu of a conversation: as usual, always or never, or
  only for some of its mail
- **Rules can clean up**: archive or delete mail some days after it came. Starred conversations,
  those you wrote in, and mail you filed in a folder or under a label stay
- **Find in a conversation**: Ctrl+F, or *Find in conversation* in the menu. Accents and capitals make no
  difference, and folded messages open when something in them matches. What you searched your mail for is
  now marked in formatted mail too
- **Contacts as a file**: the address book, or only the saved contacts, can be saved as a vCard file
- Renaming a label, folder or group renames it in your rules and saved searches too. They stopped
  finding anything. One that a rule looks for can only be deleted once the rule is changed
- A rule or search with a very large age, such as `older_than:9000y`, failed. As a rule it also kept
  the other rules, blocked senders and the spam filter from working on new mail
- A message with an enormous number of different words lost its recipients and attachments in Mailmux,
  and could keep the list of files from being made for older mail
- While the database restarts, the apps show the mail they have and try again by themselves. They
  waited half a minute, then showed an error
- Removing a contact can be undone
- **Send and archive**, when you answer or forward: the conversation leaves the inbox as you send
- **After archiving or deleting**, the next or the previous conversation can open instead of the list:
  Settings, Reading
- **Search helps along**: recent searches, people, and filters such as *Unread* to tap
- **Saved texts** can bring a subject, and blanks such as `{order number}` that are asked for when
  you insert them
- Android: the back button returns from a search, a folder or a selection to the inbox. It closed
  the app
- In the browser, emoji and Chinese, Japanese, Korean, Arabic, Hebrew, Hindi, Thai and other scripts
  show in subjects and names. They were empty boxes. The fonts come from your server (36 MB), never
  from Google
- Copying works in the browser over plain `http://` too. The buttons did nothing
- **Select everything**: with all rows ticked, one more tap takes in the whole folder or search, up to
  10,000 conversations, to archive, delete, label or mark them in one go
- **Drag mail with the mouse** onto a folder, a label, a tab, *Starred* or *Snoozed*. Ticked conversations
  go along
- A click with a hand that is not quite still opens a conversation. It could swipe the row away
- **Oldest first**: the arrows above a list turn it round, to begin with what has been waiting longest
- **Only unread**: the button above a list leaves only unread conversations. Those you open there stay
  until you leave the list. The button beside it marks everything in the list as read, with undo
- Ticked conversations can be marked as read or unread, and starred. On a phone the actions that do
  not fit are in the menu, in words
- **Days in a search** (`after:2027/01/02`) begin at your midnight. They went by the server's clock, so
  mail from the first hours of a day was missing
- Around the change to or from summer time, a snooze until next Monday could read like today, and the
  last day suggested for an out-of-office reply was a day early. *Schedule send* for tomorrow at 8:00
  was an hour off
- **Phones held sideways, low windows and large text**: the folders beside the list scroll (Drafts,
  Archive, Spam and Trash were cut off), *Send* stays on the screen, and small windows with something to
  fill in scroll too
- Screen readers say the name of the address fields, of the switches under *Customize* and *Rules*, and
  of the boxes to tick in *Storage*. They only said "text field" or "switch"
- **An answer whose message was deleted for good is sent.** When it was scheduled or kept as a draft, it
  failed with "not found". A scheduled one also stays in its conversation
- **Removing an account** says how many scheduled messages and rules it would delete. For a POP3
  account it no longer says that the mail stays at the provider: what you sent is only on your
  server. It offers to export it
- **Undo** puts mail back where it was. It put everything in the inbox, also what had been deleted
  from Archive or Sent. *Move to…* can be undone too
- Gmail: *Move to…* takes mail out of Trash and Spam. It got the label but stayed there
- Fixed: a message that was opened and archived right away could come back to the inbox for a moment.
  If the mail server refuses a move, the message now shows where it still is
- **Italian certified mail (PEC)**: the message in the envelope is shown, searched and previewed, not
  the provider's notice around it, with a word on whether the provider's signature is valid. Receipts
  join the message they are about. Genuine PEC mail was marked as likely forged
- **Mails attached to a mail** (`.eml`) open in Mailmux, with their attachments
- **See whether your mail was opened**: *Show when it is opened*, below the text, hides a picture in
  the message. Your message then says when somebody opened it, and keeps that apart from Apple Mail,
  Gmail and mail filters loading it on their own. Off unless you turn it on for a message. Needs a
  server that can be reached from the internet
- A received subject with a hidden line break could add headers to your answer, automatic replies included.
  On Gmail that could send a copy to someone else
- **Continue writing**: a draft saved in another mail program opens in Mailmux's composer, with its
  recipients, files, bold text, links and lists. Once it is sent, the original goes to Trash
- Android: **Print** a message, or save it as a PDF, from its menu. So far only the browser could
- Android: a message that crashes the system's page viewer shows as text. It could close the app
- An invitation says when **a later message changed or cancelled the event**, and no longer offers to answer the
  old one. When only one date of a series is moved or cancelled, it says that the others stay. Looks at mail
  that arrives from now on
- **Mail that did not arrive is explained**: above the notice of a mail server stands who did not get your
  message and why, in plain words. *Send again* opens a copy for those people. The notice joins the
  conversation of the message it is about
- **Send again**, in the menu of any message you sent
- **`winmail.dat` is unpacked**: the files that Outlook wraps in it show as what they are. One with nothing
  inside but Outlook's formatting no longer shows at all
- **Android**: a long press on the app's icon offers *New message*, *Search* and *Starred*
- IMAP: **folders with a quotation mark or backslash in their name** sync, and can be renamed and deleted
- **One damaged message or locked folder on the mail server no longer stops the whole account.** Many IMAP
  servers hang up when they cannot read a message, and nothing after it ever came. Mailmux now leaves it
  out, gets everything else, and asks for it again later. The same for POP3, Gmail, Outlook, Exchange and JMAP
- **What you do while the mail server is down is kept** until it is back, and then done within five minutes.
  Archiving or deleting was taken back after an hour and a half
- **No message goes out twice** because the connection broke or the mail server took long to confirm it, or because the copy for *Sent*
  could not be stored. If nobody can tell whether it was sent, Mailmux asks you. The copy is stored later
- **Refused recipients are named at once**, all of them. Mailmux tried again for 40 minutes before it said so
- A message that the mail server cannot move for now does not hold up other changes in the account
- Importing contacts from an old program keeps accents: files in Windows and other encodings are understood
- Importing a Google Takeout file: read and starred mail keeps its state also when you have labels with accents
- Reminders about unanswered mail no longer get stuck when the file of an answer is missing on the server
- When the mail server refuses to move or delete messages, for example because the mailbox is full, Mailmux says
  so and why. They just came back before
- Outlook and Exchange: one folder that the server refuses no longer stops the whole account
- *Settings → Accounts* says when the mail server cannot hand over a message or a folder. Only the log did
- The outbox shows the whole reason why a message was not sent on phones too, and banner buttons can be read on red
- IMAP: archiving, deleting and the like reach the server during a first import too. They waited for its end
- A control character in a contact, an event or a folder's name no longer makes a whole CardDAV or CalDAV
  address book, calendar or Exchange account unreadable
- `filename:`, `to:` and `cc:` find names whatever their accents, as the other words of a search do
- **Files with an accent or other special letter in their name open and download.** The server answered with
  an error, for `perché.pdf` as for `übersicht.docx`
- **Join a video call from its invitation**: a button for Meet, Teams, Zoom, Webex and a few others
- **Search finds more:** parts of joined words (`report` finds `report_final_v2.pdf`, `example` finds
  `www.example.org`), words in Chinese, Japanese and other scripts without spaces, and beginnings of words with
  `invoic*`. When no mail has the word, words that begin like it are looked for. Older mail is
  prepared for this in the background after the update
- **Drafts written on elsewhere show their latest text.** Gmail's website, Thunderbird and others keep the
  identity of a draft while it changes and when it is sent; Mailmux showed the first version it saw, and
  sometimes did so for the sent message too. Mail already stored that way is not read again
- **Mail of senders that give everything the same identity is no longer hidden**: some scanners and scripts
  do, and only their first mail was shown
- **New mail leaves the message you read alone.** With every change on the server the open conversation
  went away for a moment and came back at its top
- **Tags set in other programs stay** on IMAP accounts. Opening or starring a message in Mailmux took
  Thunderbird's tags and the *forwarded* mark off it
- Answering a message that only has HTML quotes it line by line, with its lists and tables. Lines ran
  into each other, also in search and in lists
- Plain text that other programs cut into short lines (`format=flowed`) is whole again
- A file's name can no longer hide its real ending by running backwards, as in `photoexe.png`
- Answers and forwards show in other programs (IMAP and JMAP), with the arrow next to the message
- Mail to domains with accents, such as `info@bücher.example`, is sent
- Pasted recipients such as `"Rossi, Mario" <m@x.example>` stay one. The comma cut them in two
- **Reply** goes where the sender asks for answers (*Reply-To*). It went to the sender's address, which
  for ticket systems, contact forms, some mailing lists and certified mail is often one nobody reads
- *Sent* names who a message went to, with their picture. It showed your own name on every row
- Android: **App lock** asks for your fingerprint, face or PIN before Mailmux opens (Settings, *This
  device*), at once or some minutes after you left it. Recent apps then show no mail
- **Download all** saves the attachments of a message in one zip file
- **Accounts recover by themselves**: when a mail server refuses the right password for a while, or its
  certificate had lapsed, Mailmux tries again. It asked you to reconnect the account after a single
  refusal, and dropped what you had just archived or read. Syncing no longer stops for good after
  five errors in a row
- On a shaky connection the composer still suggests your contact groups
- A mail server that does not answer no longer holds up mail sent from your other accounts
- Writing: Enter goes on with a list and a second Enter ends it. The list and quote buttons did
  nothing at the top of a message with a signature, and what you typed replaced the new item
- Much faster searches with `label:`, `is:muted` and `group:`: on 40,000 messages they took two
  seconds, now a twentieth of one

## 0.1.0-beta.8

- **Notifications per tab**: Settings, Notifications has a switch for Promotions, Updates and each
  other tab, for all your devices. A rule that always notifies still gets through
- **Rules have a form**: From, To, Subject, words, attachment or size, that contain, do not contain
  or are exactly something. Writing a search is still there, as **Write it as a search**. The choice
  to notify always or never is now near the top
- **Single addresses**, not only whole accounts, in rules, signatures, out of office, calendars,
  assistants and *Keep mail from AI*. An address signs like its account until you give it a
  signature of its own
- In the search, `from:=anna@home.example` finds exactly that address; it works for `to:`,
  `subject:` and the like too
- Building the Docker image yourself works in an unprivileged LXC container too. It stopped with
  *Cannot change ownership*

## 0.1.0-beta.7

- **Your inbox on the Android home screen**: a widget with sender, subject and first line. A tap
  opens the mail, the pencil starts a new one. Add it in **Settings, This device**, or from the
  phone's own list of widgets
- **Notifications come sooner**. Mailmux asks Gmail every 10 seconds instead of 30 and passes new
  mail on after 2 seconds instead of 5. On Android, a connection that died unnoticed while the
  phone slept is replaced after about 3 minutes; it could take 10 to 17
- If notifications are late all the same, the server's log says where the time went:
  `secs_since_sent` when one goes out, and `waited_secs` when it had to wait for the phone
- **Settings are shorter**: ten rows for every day, the rest behind six pages under *Advanced*, and
  password, passkeys and devices under your name at the top. Nothing is gone, and the search leads
  to each setting on its page. Mail accounts are there now too. *Appearance* is called *Look*, and
  *Customize* is *Swipes and buttons*
- With large text on a small phone, the buttons beside password and passkeys fit the screen

## 0.1.0-beta.6

- **Address colours** have a fourth style, made of Material 3 Expressive parts: *Shape* gives the
  sender's picture a shape and a tone of the address the mail is for
- **Android notifications need no other app**: Mailmux keeps a connection to your server itself.
  Turn them on, allow it to run in the background, done. ntfy and other UnifiedPush apps work as
  before; **Change** below the switch takes you from one to the other. Update the server first
- **Mailmux as your mail app**: on Android and Linux it opens the email addresses you tap in other
  apps, and on Android *Share* sends photos, files and text to a new message
- **Reply from the notification** on Android, with your signature and from the address the mail
  was for. It can be taken back like any other message, and if it cannot be sent, a tap opens
  the text. For senders that take no replies the button is *Mark read*
- **Notifications on Linux and Windows show the mail** too: sender, subject and first line, with
  *Archive* and *Mark read*. A click opens the conversation. More than three at once come as one.
  To show only how many there are, turn off **Sender and subject in notifications**

## 0.1.0-beta.5

- **Settings, More theme options** has Google Sans Flex as a font. It takes the place of the
  device's font in messages that bring none, and Google Sans Code shows codes, commands and
  message source. Inter stays the default
- A group can hold single addresses of an account, such as two of your Gmail aliases, and not
  only whole accounts. Lists, unread counts, search and *Empty trash* keep to them
- Each alias has its own inbox: pick it under its account at the top right. A new message
  written there goes out from that alias
- The mail list shows by colour which of your addresses a conversation is for: a bar, a fade, a
  dot, any of them together or none. **Settings, Customize** has that and the colour of each
  address
- **Starred** is in the navigation list: every conversation with a star, from any folder
- **Android notifications show the mail**: the sender with their picture or letter, the subject and
  the first line, and opened out the first attached picture and the buttons *Archive*, *Star* and
  *Mark as read*. They stack by account; tapping one opens that conversation, and the stack the inbox. The push
  service still learns nothing: the phone asks your server. **Settings, Notifications** can go
  back to only the number of messages
- **Several calendars**: connect any number of Google, Outlook and CalDAV accounts. One is the main
  one, each mail account can have its own, and the arrow next to *Add to calendar* picks another
  for a single event. Changes and cancellations follow an event to where it is
- Signing in with Google always lets you pick the account

## 0.1.0-beta.4

- The Android, Linux and Windows apps say when there is a newer version, and download the file
  for the device. They learn of it from your server
- Pulling the list down asks the mail providers for new mail. Until now it only showed again
  what your server already had. On a computer there is a button above the list, and the key `u`
- When there is no new mail for a reason, it is said: the provider did not answer, the account
  needs a new sign-in, or older mail is still being imported. *Sync now* says it too
- While the first import of an account runs, a line above the inbox shows how far it is and
  about how long it still takes
- **Settings, About** shows the server's version too, and *Report a problem* opens the form on
  GitHub with versions and system filled in. You see first what goes in
- **An account's sync no longer stops for good at one odd message.** A `€` in the wrong place of
  a link crashed it, and the account still said *Active*. Such a message is now kept without its
  text at worst, and a crashed sync starts again by itself
- **Gmail: new mail comes during the import, and the import goes on steadily.** Google allows far
  less since May 2026, about 100 messages a minute; Mailmux asked for more and was refused over
  and over. The number of messages to import is right now, too
- Mail with a wrong or missing character set reads right, and so do UTF-7, UTF-32 and file names
  sent in pieces. Attached text files arrive exactly as they were sent
- *Other addresses* is a list, with a field for the name and one for the address
- A swipe that is set to *Nothing* changes the tab of the inbox
- The apps reconnect by themselves at once when you come back to them; phones cut the connection
  in the background. *Server unreachable* goes on trying as well, and a page that could not be
  loaded meanwhile loads by itself
- What takes longer to load says what it is, and after a few seconds what it waits for, for how
  long, and how much has arrived

## 0.1.0-beta.3

- **Android: uninstall the old app first, then install this one and sign in.** It is called
  `com.lucacraft89.mailmux` now, so it cannot update the old one in place
- Pictures in mail show at once, fetched by your server without tracking pixels. *Ask before
  showing pictures* in the settings brings the question back; Spam and likely scams always ask
- The mail list names the first two files of a conversation; tap one to open it. A setting
  brings the paperclip back
- Two fingers make a mail bigger and smaller, and plain text too; on a computer, a trackpad or
  Ctrl and the wheel. A label shows the size and says when it is back at the default
- The settings have a search
- **Administration, Updates** says when there is a new version. In a Proxmox container, on
  Debian or Ubuntu it installs it too, and goes back by itself if it does not start. Run
  `mailmux-update` by hand this once: the button works from the next version on
- The older mail below an answer folds away also where a footer or a picture follows it
- Fixed: new mail waited until the first import of an account was done, which takes hours for
  a big mailbox. It now comes in within half a minute, with a notification
- Fixed: "Sync now" did nothing while an account waited after an error
- Fixed: on Windows, a mail taller than expected could stay cut off
- Fixed: in the web app, menus, dialogs and notices over a mail did not react to taps
- With a dark theme, mail made for a white page turns dark too. The sun button below a message
  shows it as it was made; *Dark mail* in the settings turns it off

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
