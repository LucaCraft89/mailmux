---
title: 'Phishing warnings and tracker blocking'
description: 'How Mailmux checks senders, links and attachments, blocks trackers, verifies signatures and opens OpenPGP-encrypted mail.'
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

## See whether your mail was opened

**Show when it is opened**, below the text of a message you write, hides a tiny picture in it. It is
off for each new message. In *Sent* an eye shows how it went, and the message itself has the details:

| | |
| --- | --- |
| Opened | Somebody opened it. Opening it again within ten minutes counts once |
| Loaded automatically | Only a program loaded the picture. It may not have been read |
| No sign yet | Not opened, or the mail program of the recipient shows no pictures |

Mailmux takes these for programs: the privacy protection of Apple Mail, which loads all pictures
whether or not the mail is read, Gmail looking at a mail beforehand, scanners, and anything that
loads the picture within ten seconds of sending. Opening a mail in Gmail or Yahoo also goes through
their servers, but only when it is shown, so that counts.

It stays a guess:

- It can't say **who** opened it. With several recipients, or after a forward, it may be anybody.
- Recipients with Apple Mail often stay at *Loaded automatically* forever. Mailmux itself, and others
  that block trackers, never load the picture.
- A filter that poses as a normal browser and comes late counts as an opening.
- With Gmail, Outlook, Exchange and JMAP accounts your own copy in Sent has the picture too. Opening
  that copy in another mail program counts.
- Hidden pictures can make a message look like spam.

Mailmux keeps the time and the kind of program, never an address or place. Still, people do not
expect it: in the EU, hidden pictures generally need the consent of the recipient, more so if you
write for a business. A [read receipt](#read-receipts) asks them openly.

The button is there when `MAILMUX_PUBLIC_URL` is an `https://` address others can reach. A proxy that
asks for a login must let `/api/v1/pictures/` through. Encrypted messages can't have it.

## Signed mail

S/MIME and OpenPGP signatures are checked and shown.

## Certified mail (PEC)

Italian certified mail arrives in an envelope of the provider. Mailmux shows the message in it, with
its files, and says whether the provider's signature is valid. **Show envelope** has the original
parts, `postacert.eml` and `daticert.xml`. Receipts are filed under the message they are about.

Anyone can write *Per conto di* or *Posta certificata* in a mail. If the signature is missing or not
valid, Mailmux says so and warns as it does for forged senders.

To use a PEC address, add it like any other IMAP account. For legal proof keep the
whole message: **Download original** in the menu under it.

## Encrypted mail

Mail encrypted with OpenPGP (PGP, GPG) opens like any other once Mailmux has your private key, and
you can write encrypted yourself:
**Settings**, your name at the top, **Encrypted mail**.

- **Add your key**: export the *private* key from the program that has it (Thunderbird, Kleopatra,
  GnuPG, Proton) and choose the file. The passphrase is used once and not kept.
- **Make a new key** if you have none. Give the public key to people who should write to you
  encrypted, and save the whole key somewhere safe.

With GnuPG on a computer this writes the file:

```bash
gpg --armor --export-secret-keys you@example.com > key.asc
```

Good to know:

- **Your server opens the mail**, with a key it stores encrypted. That suits a server of your own.
  If somebody else runs it, they could read that mail too.
- Encrypted mail **cannot be searched** by its text, is not kept on your devices, and assistants and
  AI features never see what is in it.
- **To write encrypted**, press **Encrypt** in the composer. Mailmux looks for the recipients' public
  keys at their mail domain, then at keys.openpgp.org. For somebody whose key is in neither place,
  choose **Add their key**.
- Subject, text and files are encrypted, and the message is signed. Who writes to whom, and when, is
  not hidden. Each message carries your public key, so the others can answer encrypted.
- Answers to encrypted mail are encrypted too. Without encryption, the original text is left out.
- Messages that were changed on the way stay closed. So does mail encrypted with S/MIME, for now.

## Two-factor login

**Settings**, your name at the top, **Two-step verification**: scan the code with an app such as Aegis,
Ente Auth or Google Authenticator, and **save the recovery codes**. Each works once if you
lose the phone. An admin can also reset it.

**Passkeys** sign you in with a fingerprint, a face or a security key, instead of password
and code. In the apps for Android, Linux and Windows choose **Sign in with the browser**.

## App lock

On Android, Settings, **This device**, **App lock** asks for the fingerprint, face or PIN of your phone
before Mailmux opens. Choose how soon it locks after you leave. The list of recent apps shows no mail
then. Notifications and the home screen widget still do: hide the former in the settings of your phone.

## Devices

**Settings**, your name at the top, shows where you are signed in and signs out devices, for instance a
lost phone. That also removes the mail they kept for offline use, the next time they
connect, and stops their notifications. A new sign-in sends a notice to your other devices.
