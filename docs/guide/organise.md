---
title: 'Rules, labels and filters for all accounts'
description: 'One set of mail rules and labels for Gmail, Outlook and IMAP together, working on the server. Import filters from Gmail and Thunderbird.'
---

# Rules, labels, order

## Labels

Mailmux labels work on every account, also where the provider has none. A conversation
can have several, each with a colour. Gmail labels and Outlook categories are shown as
well and stay with their provider.

## Notes

**Add a note**, in the menu of an open conversation, keeps what you want to remember about it:
"called them, they send a new invoice". It stands above the messages and its icon in the list. Only
you see it. It is never sent, and assistants you connect cannot read it. `has:note` finds all of
them, `note:invoice` those with a word.

## Rules

Settings, **Rules**: *when new mail is like this, then do that*. Fill in the conditions
and choose what happens.

| When | Then |
| --- | --- |
| From contains *news@shop.example* | Archive, mark as read |
| Subject contains *invoice*, Attachment: yes | Label *Bills*, star |
| All mail of *club@home.example* | Move to a folder or tab |
| From contains *school.example* | Always notify, even in quiet hours |
| From contains *shop.example*, Subject does not contain *order, tracking, shipping* | Don't notify |

- Put commas between several words or addresses: one of them is enough. With *does not
  contain*, none of them may be there.
- **Account or address** keeps a rule to one account, or to a single address of it.
- You see at once what it would catch.
- **Clean up** archives or deletes the mail some days after it came: codes after a day, offers
  after a month. Starred conversations, those you wrote in or have a note on, and mail you
  filed in a folder or under a label stay. If you change what a rule is about, it lets go of
  mail that no longer fits. Deleted mail goes to the Trash first.
- **Write it as a search** takes everything that works in [search](./search), for what the
  form cannot say.
- **Also apply to matching mail already here** tidies up what is there.
- **Create a rule** in the menu of a conversation starts with its sender.
- **Import filters** takes those of Gmail and Thunderbird.
- A rule can **call a webhook**: Home Assistant, n8n and the like.
  [What it sends](../install/extras#webhooks).

Rules run on the server, so they work while all your devices are off.

## Tabs

Drag mail to another tab, or **Move to tab** in its menu, and tick *All mail from this
sender* to keep it that way. Settings, Inbox and clean-up, **Your tabs** makes new ones.

Tired of notifications for Promotions or Updates? Settings, Notifications, **Notify me
about** has a switch for each tab, for all your devices. **Accounts and addresses** below
them turns off a whole account or one of its addresses. A rule with *Always notify* still
gets through.

For one sender, open a mail and choose **Notifications from this sender** in the menu: always,
never, or never for some of its mail, such as a shop's offers but not its parcels.

## Sign-in codes

When a message brings a code to sign in or confirm with, **Copy code** stands in the list
and in the message, for a day. Mail with a warning badge does not get the button.

## Less mail

- **Unsubscribe** next to the sender of a newsletter does what it says, with one tap
  where the sender supports it.
- **Settings, Inbox and clean-up, Newsletters** lists who sends them, how much you read, and who still writes
  after you left.
- **Block sender** sends their mail to spam, for an address or a whole domain.
- **Spam filter**, in the menu of an IMAP or POP3 account, learns from what you mark as
  spam. Off by default.

## Folders and space

**Folders** in the account's menu creates, renames and deletes folders at your provider.
**Settings, Inbox and clean-up, Storage** finds what takes up space.
