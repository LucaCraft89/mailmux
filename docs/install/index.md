---
title: 'Install a self-hosted mail client'
description: 'What Mailmux needs and three ways to install it: Docker Compose, a Proxmox LXC container, or Debian and Ubuntu without Docker.'
---

# Install Mailmux

Mailmux is one server that you run, and apps that sign in to it. The server
collects the mail of all your accounts, so it needs to run all the time: on a
home server, a NAS, a small rented machine.

It is a mail **client**. It never receives mail from the internet, so you need
no MX record, no fixed address and no open port 25. Your mail stays at your
providers too.

## What you need

| | |
| --- | --- |
| Processor | Two cores, x86-64 or ARM (64 bit) |
| Memory | 2 GB. The optional extras need more: [virus scan](./extras#virus-scan) 3 to 4 GB, [language models](../admin/ai) 1 to 6 GB |
| Disk | About 2 GB, plus roughly the size of your mail |
| Address | A name such as `mail.example.org` with HTTPS, for Gmail, Outlook, passkeys and notifications |

## Choose a way

| | Good for |
| --- | --- |
| [Docker](./docker) | Most people. A script asks a few questions, and extras are one line each |
| [Proxmox container](./proxmox) | A Proxmox server: one command in its shell makes the container and installs everything |
| [Without Docker](./native) | A virtual machine or server with Debian 13 or Ubuntu 24.04 |

Then put a [reverse proxy](./proxy) with HTTPS in front. If you have none yet,
the Docker setup can do that part too, with its own certificate or through a
[Cloudflare Tunnel](./cloudflare).

## After that

1. Open the address. The first visit asks you to create the admin account.
2. [First steps for admins](../admin/): what to set up before you invite anybody.
3. [Add your mail accounts](../accounts/).
4. [Install the apps](../apps/).
