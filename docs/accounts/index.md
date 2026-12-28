---
title: 'Mail accounts that work with Mailmux'
description: 'Gmail, Outlook, iCloud, Fastmail, Proton and any Exchange, IMAP, POP3 or JMAP mailbox in one self-hosted unified inbox: what each needs and how syncing works.'
---

# Mail accounts

Each user adds their own accounts in **Manage accounts, Add account**. All of
them meet in the unified inbox.

| Your mail is at | Use | Before the first one |
| --- | --- | --- |
| Gmail, Google Workspace | [Gmail](./gmail) | The admin registers an app with Google, once |
| Outlook.com, Hotmail, Microsoft 365 | [Outlook](./outlook) | The admin registers an app with Microsoft, once |
| iCloud, Yahoo, GMX, Libero, your own server, nearly everybody else | [IMAP](./imap) | Nothing |
| Fastmail, Stalwart | [JMAP](./jmap), or IMAP | A token |
| Proton Mail | [Proton Bridge](./proton) | A paid Proton plan |
| Your company's own Exchange server | [Exchange](./exchange) | Nothing |
| Something with only POP3 | [POP3](./imap#pop3) | Nothing |

## What happens to your mail

Mailmux makes a copy and keeps it in step in both directions: what you read,
archive or delete here is read, archived and deleted at your provider, and the
other way round. The first download starts with the newest mail and can take hours
for a large mailbox. You can use Mailmux meanwhile: new mail comes in between, and a line
above the inbox shows how far it is and about how long it still takes.

If you remove an account, its copy goes and nothing changes at the provider.

## Several accounts

- The round button at the right of the search bar shows one account, one group or
  all of them, in every folder.
- **Groups** put accounts together, such as *Work*, or single addresses of them: tick
  only the aliases you want. Search knows groups: `group:work`.
- **Other addresses** are aliases whose mail arrives in the same account. Mailmux
  finds most by itself; replies come from the one that was written to. The plus adds
  one, with the name it sends with if you like; a pasted `Shop <shop@example.org>` fills in both.
- Mail that arrives in two of your accounts is one conversation.

## Moving house

**Import mail** adds mbox and eml files to an account, for instance from
Thunderbird, Apple Mail or Google Takeout. **Export mail** makes an mbox file of
an account or folder. Both are in the account's menu.
