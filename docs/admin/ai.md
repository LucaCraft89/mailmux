---
title: 'Self-hosted AI for email: search, summaries, MCP'
description: 'Optional AI for your mail that can run on your own server: search by meaning, summaries, drafts and assistants through MCP. Off until you turn it on.'
---

# AI features

Optional, and off until you set them up. Everything here can run on your own
server; what leaves it is said each time.

## Search by meaning

Search can also find mail that says the same thing in other words or in
another language: `electricity bill` finds "Fattura luce". A small language
model does this on your own server, without a graphics card, and no mail
leaves it. Add to `.env`

```bash
COMPOSE_PROFILES=ai
MAILMUX_AI_URL=http://ollama:11434
```

and run `docker compose up -d`. Mailmux has Ollama download the model
(EmbeddingGemma, about 620 MB; [Google's terms](https://ai.google.dev/gemma/terms)
apply), then reads your mail in the background, newest first. A message takes
up to about half a second on four cores and Mailmux rests as long as it works,
so 100,000 messages can take a day. Allow about 1 GB of memory and 4 KB of
database per message.

Afterwards a search shows the switch **By meaning**. Ordinary words are looked
for by meaning; `from:`, `after:`, `"exact phrases"` and `-excluded` still work
as filters. The start of each message is read (about 1,500 characters), not its attachments.

`MAILMUX_EMBED_MODEL` picks another of [Ollama's embedding models](https://ollama.com/search?c=embedding);
all mail is then read again. `MAILMUX_AI_URL` may also point to another machine or to a
different server with OpenAI's `/v1/embeddings`, which then gets to read your mail, except what users keep from AI outside
the server (Settings, AI and agents, Keep mail from AI); that mail is then not found by meaning.

## Summaries, drafts and the assistant

A language model can summarise a conversation and draft messages. It runs only
when a user presses the button, gets the text of that one conversation (not the
contents of attachments), and sends nothing itself. Set it up in the app under
**Administration → AI**:

- **On your own server:** add `COMPOSE_PROFILES=ai` to `.env`, run
  `docker compose up -d`, then `docker compose exec ollama ollama pull gemma3:4b`
  (3.3 GB). Address `http://ollama:11434`, model `gemma3:4b`, no key. No mail
  leaves the server. It needs about 6 GB of memory for the model. On
  four cores a draft took about 10 seconds and the summary of a short
  conversation 30 to 60; a long conversation takes minutes. Smaller models
  (`gemma3:1b`) made too many mistakes to be useful.
- **At a provider:** any with OpenAI's chat API. Enter the address from its
  documentation (`https://…/v1`), the model's name and your API key, which is
  stored encrypted. The provider gets to read those conversations and may
  charge for them; each user agrees once before the first one is sent.

Without encryption (`http://`) only addresses in your own network are accepted.
An Ollama you run elsewhere needs `OLLAMA_CONTEXT_LENGTH=12288`, or it drops the
start of long conversations.

The **assistant** looks things up in the mail and proposes changes, which the
user confirms. It needs a model that can use tools; `gemma3` cannot, and the
app says so. In tests `qwen2.5:7b` (4.7 GB) worked but often gave up too early
and took up to a minute and a half per question on four cores: for the assistant
a larger model, on a graphics card or at a provider, is worth it.

Under **Another model for writing** you can name a second model for drafts and the
assistant, on your server or at a provider; summaries, questions and the digest
stay with the first. A second model on the same machine needs its own memory.
Users agree to each company by itself.

Each user can ask 60 times an hour, and can hide
the buttons in Settings.

## Assistants from outside

Claude and other assistants that speak MCP can use the mail of one user, as far
as that user allows. There is nothing to set up as an admin, apart from an
address the assistant can reach. See [AI and assistants](../guide/ai#assistants-from-outside).
