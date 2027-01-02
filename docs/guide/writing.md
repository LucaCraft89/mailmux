---
title: 'Writing and sending'
description: 'Scheduled send, undo send, aliases, signatures and large attachments in Mailmux.'
---

# Writing and sending

- **Format**: Markdown with a preview, formatted text, or plain text. Settings, Writing
  picks the one you start with.
- **From**: the account that was written to, or its alias. You can change it. Gmail's
  addresses under *Send mail as* are there by themselves, with their names.
- Paste or drop pictures and files. Large ones upload in pieces and survive a bad
  connection.
- Drafts are saved as you type and are there on every device.

<Shot src="compose.webp" dark="compose-dark.webp" alt="Writing a message" />

## Send, and take it back

After **Send** there are ten seconds to undo it; Settings changes the time. The arrow
next to it offers:

- **Schedule send**: the server sends it, so your devices may be off.
- **Forward as attachment**, in the menu of a message: it goes along whole, as an `.eml` file, which is what
  those who look into phishing ask for. To forward several, tick the conversations and choose it in
  the menu of the bar (up to 50 messages and 25 MB).
- **Send and archive**, when you answer or forward: the conversation leaves the inbox as you send.
  On a phone it is behind the three dots next to **Send**.
- **If no answer in 3 days**: brings the conversation back when nobody replied.

**Ask for a read receipt**, below the text, asks the recipients to confirm that they
opened the mail. Who did is shown on your message in *Sent*. Many mail programs ignore the
request and others let people refuse, so no receipt does not mean unread.

**Show when it is opened** goes further: it hides a tiny picture in the message, which the mail
program of the recipient loads from your server. Nobody is asked. See
[what it can and cannot tell](./safety#see-whether-your-mail-was-opened).

If the server of your provider refuses a message, the notice says why, and the message
stays in the **Outbox** until you decide.

## When a message does not arrive

Sometimes the refusal comes later, as a mail from a *Mail Delivery System*. Mailmux puts it with the message
it is about and says above it who did not get it and why: no such address, a full mailbox, a file
too big. **Send again** there opens a copy for those people only, so that you can correct the address.

Any message you sent has **Send again** in the menu under it (three dots).

## Drafts from other programs

What you began in another mail program or on your provider's website is in *Drafts* too. Open it
and press **Continue writing**: recipients, text and files move into Mailmux's composer. Bold text,
links, lists and quotes stay; pictures in the text, tables and colours do not. The original goes to Trash once the message is sent, and stays
where it is if you change your mind.

## Less typing

- **Signatures** for each account, one for new messages and one for replies.
- **Saved texts**: pieces you write often, inserted with a button. One can bring a subject for
  new messages, and blanks such as `{order number}`, which Mailmux asks for.
- **Groups of contacts**: type the name of the group in *To*.
- **Draft with AI**, if [the admin set it up](../admin/ai): say in a few words what you
  want. You read and send it yourself.

## Out of office

Settings, **Out of office**: a text, the first and last day, and which accounts
or single addresses answer.
Each person gets it once. Newsletters and lists get none.
