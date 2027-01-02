---
title: 'Search all mail accounts at once'
description: 'Gmail search operators for every account: from:, has:attachment, older_than: and the words inside PDF and Office files.'
---

# Search

Type words, and combine them with operators as in Gmail:

`from:maria invoice has:attachment after:2026/01/01`

| | Finds mail |
| --- | --- |
| `invoice march` | with both words, in the text, the subject or an attachment |
| `"exactly this"` | with these words in this order |
| `invoic*` | with words that begin so |
| `-word` | without it. Works before operators too: `-from:shop.com` |
| `a OR b`, `(a b)` | with either; brackets group |
| `from:`, `to:`, `cc:`, `bcc:` | by a name, an address or a domain |
| `subject:` | by the subject |
| `from:=anna@home.example` | with `=`, the whole value and nothing more. Also for the others above and `filename:` |
| `has:attachment`, `filename:pdf` | with files |
| `in:inbox`, `in:sent`, `in:archive`, `in:trash`, `in:spam`, `in:anywhere` | in a folder. The name of your own folder works too |
| `is:unread`, `is:read`, `is:starred`, `is:important`, `is:muted`, `is:snoozed` | in this state |
| `label:work` | with a label |
| `has:note`, `note:invoice` | with a note of yours, or words in it |
| `account:`, `group:work` | of an account or a group of accounts |
| `category:promotions` | in a tab |
| `trust:suspicious` | with this [badge](./safety#the-badge) |
| `after:2026/01/31`, `before:` | from a day on, or before it, by the clock of your device (in rules and for assistants: of the one you used last) |
| `newer_than:7d`, `older_than:1y` | by age: `d`, `m`, `y` |
| `larger:10M`, `smaller:100K` | by size |

An operator applies to several words with brackets: `subject:(train ticket)`.

Tap the search bar for filters, your last searches and, once you type a name, the people it
fits. The last searches stay on the device, and signing out removes them.

## Keep a search

**Save search** puts it into the navigation as a smart folder, on every device.

A search is also what makes a [rule](./organise#rules).

## In one conversation

Ctrl+F, or **Find in conversation** in the menu of the open conversation, looks through all its
messages and opens those that are folded. Enter goes to the next place, Shift+Enter back.

## By meaning

If [the admin set it up](../admin/ai#search-by-meaning), the switch **By meaning** also
finds mail that says the same in other words or another language.

## Ask your mail

*When is my flight to Berlin?* With a [language model](./ai) you get an answer, with
the messages it comes from.
