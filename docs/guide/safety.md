---
title: 'Phishing warnings and tracker blocking'
description: 'How Mailmux checks senders, links and attachments, blocks trackers and verifies S/MIME and OpenPGP signatures.'
---

# Safety and privacy

## The badge

Each message you open is checked: is the sender who they claim to be, does the name match
someone you know, where do links really lead, can an attachment run programs?

| | |
| --- | --- |
| Trusted | The address is verified, and you know it |
| Nothing | Nothing unusual |
| Careful | Something does not add up |
| Suspicious | Looks like fraud. The list shows it as well |

Tap it to see why. It is advice, not a verdict: mail without a badge can be bad too.

## Details of a message

Tap the line under the sender, *to you and others*, to see everybody the message names, with
buttons to copy their addresses. Below it stands how the message arrived:

| | |
| --- | --- |
| Mailed by | The domain whose server sent it, confirmed by SPF |
| Signed by | The domain that signed it, confirmed by DKIM |
| Security | Whether it reached your provider encrypted |

A line is missing where nobody confirmed it. Mailmux does not show what only the sender claims.

## Pictures

Pictures from the web show at once. Your server fetches them, without tracking pixels, so
senders do not learn your address or device. They can still tell that a mail was opened.
In Spam and in likely scams pictures wait until you press **Show images**.

Would you rather not tell senders anything? Turn on **Settings, Reading, Ask before
showing pictures**. You then choose for each message, or always for a sender.

## Read receipts

When a sender asks for a read receipt, Mailmux shows who would get it and asks you.
Nothing is sent unless you press **Send receipt**. Likely scams and mail in Spam can't ask.

## Signed mail

S/MIME and OpenPGP signatures are checked and shown. Encrypted mail is not supported yet.

## Two-factor login

**Settings**, your name at the top, **Two-step verification**: scan the code with an app such as Aegis,
Ente Auth or Google Authenticator, and **save the recovery codes**. Each works once if you
lose the phone. An admin can also reset it.

**Passkeys** sign you in with a fingerprint, a face or a security key, instead of password
and code. In the apps for Android, Linux and Windows choose **Sign in with the browser**.

## Devices

**Settings**, your name at the top, shows where you are signed in and signs out devices, for instance a
lost phone. That also removes the mail they kept for offline use, the next time they
connect, and stops their notifications. A new sign-in sends a notice to your other devices.
