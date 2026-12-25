---
title: 'Extras: virus scan, OCR, AI'
description: 'Optional parts of a Mailmux server: ClamAV virus scan, text recognition in scans, and local language models.'
---

# Extras

All of these are off by default and can be turned on at any time. The commands
are for Docker; without it, see [the packages](./native#extras). `.env` is in the
folder of Mailmux.

Several at once: `COMPOSE_PROFILES=ai,antivirus`.

## Search in scans

Search finds the text in PDF, Office and text files. To also find it in
scanned PDF files and photos, take the image whose name ends in
`-ocr`. In `.env`:

```bash
MAILMUX_IMAGE=ghcr.io/lucacraft89/mailmux:beta-ocr
```

and run `docker compose up -d`. If you build Mailmux yourself, set
`MAILMUX_VARIANT=ocr` instead and run `docker compose up -d --build`.

This image adds Tesseract and Poppler to a small Debian instead of the bare
standard one, so it is larger (about 400 MB instead of 170) and needs updating
more often. Mail that is
already there is read too, newest first, one page at a time at low priority:
a page takes about a second, and a large mailbox can take hours. Of each file
the first 10 pages are read, and of each message the first 10 files.

It reads English and Italian. For others, build with
`docker compose build --build-arg OCR_LANGUAGES=eng+ita+deu`, using [Tesseract's codes](https://tesseract-ocr.github.io/tessdoc/Data-Files-in-different-versions.html). Outside Docker, install `tesseract` and `pdftoppm` and
set `MAILMUX_OCR=eng+ita`.

## Virus scan

[ClamAV](https://www.clamav.net) can check attachments on your own server; no
file leaves it. Add to `.env`

```bash
COMPOSE_PROFILES=antivirus
MAILMUX_CLAMAV=clamav
```

and run `docker compose up -d` (several profiles: `COMPOSE_PROFILES=ai,antivirus`).
The first start downloads the list of known viruses and takes some minutes. ClamAV keeps
that list in memory: its makers ask for 3 GB at least, 4 GB better. A ClamAV that runs
elsewhere works too, as `host:port`; the files travel to it unencrypted.

Files are checked when a message is opened and again when one is downloaded or
forwarded, because a new virus is often unknown on the day it arrives. An infected
file is marked, comes out only after a warning, and is not forwarded. When
ClamAV is down, files can still be downloaded and the app says they could
not be checked.

It finds known viruses only. New ones, password-protected archives and links to bad sites
pass, so "no known virus found" does not mean a file is safe.

## Search by meaning and language models

See [AI features](../admin/ai).

## Proton Mail

See [Proton Mail](../accounts/proton).

## Webhooks

A rule can call another server when mail arrives. By default only `https`
addresses on the internet can be called, so that nobody uses Mailmux to poke
around your network. To reach your own services, such as Home Assistant or
n8n, list them in `.env`:

```bash
MAILMUX_WEBHOOK_HOSTS=homeassistant.lan:8123,192.168.1.20
```

Without a port every port of that host is allowed, and plain `http` is too.
Every user of this Mailmux can then make rules that call them.

## Own certificate authorities for signed mail

S/MIME signatures count when an authority in Mozilla's list for email issued
the certificate. That list is built in and updated with Mailmux. If your
company or certified mail provider has its own authority, put its certificates
(PEM, several in one file are fine) in the data volume and name the file in
`.env`:

```bash
MAILMUX_SMIME_CA_FILE=/var/lib/mailmux/smime-ca.pem
```

Without Docker any path will do that the user `mailmux` can read. The server does not start if it cannot read the file.
