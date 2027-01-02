---
title: 'Calendar and contacts from your mail'
description: 'Invitations, tickets and plans in mail go to Nextcloud, iCloud, Outlook or Google Calendar. Contacts come from CardDAV.'
---

# Calendar and contacts

## Invitations and bookings

An invitation shows its time, place and guests above the message; answer it there, and
join its video call with one tap. An invitation that a later message changed or cancelled says so. Flights,
trains, hotels, tables and parcels that shops describe in their mail get a card too, and
so do plain sentences such as *Dinner on Saturday at 8?*

**Settings, Calendar** connects the calendars they go to, as many as you like: two Google
accounts, a Nextcloud and an Outlook, for example.

| | |
| --- | --- |
| Nextcloud, iCloud, Fastmail, any CalDAV server | Address, username, app password |
| Google Calendar | Sign in, if [the admin enabled it](../accounts/gmail#_5-google-calendar-optional) |
| Outlook.com, Microsoft 365 | Sign in, if [the admin enabled it](../accounts/outlook#_3-calendar-optional) |

**Add to calendar** is then one tap. *Add events automatically* does it by itself, for
people you know and senders whose address is verified, and keeps up with changes.

With more than one connected:

- One is the **main** calendar. Everything goes there unless you say otherwise.
- **Events from mail to** gives a mail account or a single address its own calendar, so that invitations to your
  work address go to the calendar of your work.
- The arrow next to **Add to calendar** puts a single event into any other. If it was in one
  already, it moves.
- Changes and cancellations follow an event to where it is.
- *Add events automatically* is set for each one.

Mailmux never writes guests into Google and Outlook calendars, because both would send them
an invitation. When the invitation went to that same Google or Outlook address, the event is
there already and Mailmux leaves it alone. A few rare repetitions (*every month on the 31st*)
have no counterpart in Outlook; Mailmux says so and adds nothing.

## Contacts

Mailmux fills your address book as you send and receive mail. In **Settings, Contacts** you
can correct names, import a vCard file, join several addresses of one person, merge
duplicates and make groups. The download button saves the list you see as a vCard file,
for your phone, another program or another Mailmux.

**CardDAV** (Nextcloud, iCloud, Fastmail) brings in your existing address book every six
hours. Changes you make in Mailmux stay in Mailmux, unless you turn on **Save my changes
there too**: then new contacts, names you change and addresses you join reach the server
within seconds. Mailmux never deletes a card there, and leaves phone numbers, photos and
everything else on it alone. A contact deleted on the server then also leaves Mailmux.
