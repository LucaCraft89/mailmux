---
title: 'Install in a Proxmox LXC container'
description: 'One command makes a Debian LXC container on Proxmox VE and installs the self-hosted mail client Mailmux in it.'
---

# Proxmox container

One command makes a small Debian container (LXC) and installs Mailmux in it,
without Docker.

## Set up

Open the **Shell** of your Proxmox node, as root, and run:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/proxmox.sh)"
```

It asks a few questions. Enter accepts what is in brackets:

```text
The address people will open, for example mail.example.org: mail.example.org
Container ID [105]:
Name [mailmux]:
Storage for its disk (local-lvm, tank) [local-lvm]:
Disk in GB (about 2 GB, plus your mail) [20]:
CPU cores [2]:
Memory in MB [2048]:
Network bridge [vmbr0]:
Address: dhcp, or for example 192.168.1.50/24 [dhcp]:
```

A few minutes later it shows the address of the container and the **master
key**.

::: danger Save the master key now
Put it in a password manager or on paper, away from this machine. It opens the
stored passwords and your backups. Without it a backup is worthless.
:::

Point your [reverse proxy](./proxy) to port 8080 of the container, open your
address and create the admin account.

::: tip Give it a fixed address
With `dhcp`, reserve the address in your router, or the proxy loses the
container when it changes.
:::

## What it makes

An unprivileged container with Debian 13, PostgreSQL and Mailmux as a system
service, started with the node. The option *nesting* is on, because the system
in the container uses it to protect its services.

What is where inside is the same as [without Docker](./native#what-is-where).
Open a shell in the container with `pct enter 105`.

::: info Test it and tell us
The installation inside the container is tested with every change. The part
that runs on the node was written from Proxmox's documentation and has not
been tried on a real node yet. If something goes wrong there, please
[open an issue](https://github.com/LucaCraft89/mailmux/issues) with what it printed.
:::

## Without questions

```bash
URL=mail.example.org CTID=120 NAME=mailmux STORAGE=local-lvm DISK=50 CORES=2 MEMORY=2048 BRIDGE=vmbr0 IP=192.168.1.50/24 GATEWAY=192.168.1.1 bash -c "$(curl -fsSL https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/proxmox.sh)"
```

## By hand

1. Make an unprivileged container from the Debian 13 template, with nesting on.
2. In it, follow [Without Docker](./native).

## Backups

Proxmox's own backups (vzdump, Proxmox Backup Server) hold the whole container,
master key included, so whoever has such a backup can read your mail. Encrypt
them. Mailmux makes [its own backups](../admin/backups) as well, which are
encrypted and small.

## Docker in a container

It works, but Proxmox advises against it, and updates of Proxmox have broken it
before. Use this page, or [Docker](./docker) in a virtual machine.
