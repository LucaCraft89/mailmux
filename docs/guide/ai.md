---
title: 'AI summaries, drafts and assistants'
description: 'Summaries, drafts and answers about your mail from a model you pick, and assistants through MCP that never send without you.'
---

# AI and assistants

Mailmux works without AI. These appear when [the admin sets up a model](../admin/ai), and
you can hide them in Settings.

| | |
| --- | --- |
| **Summarise** | A long conversation in a few lines |
| **Draft with AI** | A message from a few words of yours |
| **Ask your mail** | An answer, with the messages it comes from |
| **Mail digest** | What came in, on request or every day |
| **Assistant** | Looks things up and proposes what to do. You confirm each change |

Below every answer stands which model wrote it and where it runs. If that is a company
and not your own server, Mailmux asks before the first message goes there.

## Keep mail from AI

Settings, AI and agents, **Keep mail from AI**: people, labels and accounts that no AI outside your
server gets to read, whoever asks.

## Assistants from outside

Claude and other programs that support MCP can work with your mail: *find the invoice from
March and put it on my list*.

1. **Settings, AI and agents, AI assistants, Connect assistant**.
2. Choose which accounts it sees, or only mail with certain labels, and whether it may
   organise mail and write drafts, or just read.
3. Give the program the address and key you see. Those that can sign in, such as claude.ai,
   need only the address, `https://mail.example.org/mcp`.

For Claude Code:

```bash
claude mcp add --transport http mailmux https://mail.example.org/mcp --header "Authorization: Bearer YOUR-KEY"
```

An assistant can **never send or delete by itself**: it asks, you get a notice, look at the
message and decide.

::: warning
What it reads goes to the company that runs it. And a mail can contain text that tries to
give the assistant orders. Give it as little as it needs.
:::

**Settings**, your name at the top, **Recent activity** shows what each one did.
