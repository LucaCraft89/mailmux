---
title: 'Email notifications with ntfy and UnifiedPush'
description: 'Get new mail notifications on Android without Google: set up ntfy or another UnifiedPush app with Mailmux, with screenshots.'
---

# Notifications with ntfy

::: tip You may not need this
On Android, Mailmux can [keep the connection itself](./android#notifications), without another
app. ntfy is worth it if other apps on your phone use it too.
:::

[ntfy](https://ntfy.sh) is a free app that waits for news and wakes other apps.
It works without Google, and you can use the public server or your own.

What passes through ntfy only says that there is new mail, and is encrypted between your
server and your phone. The app then asks your server what came, and shows it.

## 1. Install ntfy

From [F-Droid](https://f-droid.org/packages/io.heckel.ntfy/),
[Google Play](https://play.google.com/store/apps/details?id=io.heckel.ntfy) or
[its releases](https://github.com/binwiederhier/ntfy-android/releases).

Open it once and allow notifications.

## 2. Let it run in the background

ntfy shows a red card: *Battery optimization should be off for the app*. Tap
**Fix now** and allow it.

::: warning Do not skip this
Otherwise Android puts ntfy to sleep and notices arrive late or never. In our tests
this alone decided whether they came. Some phones (Xiaomi, Huawei, Samsung, OnePlus)
have a second switch for it; [dontkillmyapp.com](https://dontkillmyapp.com) shows
where.
:::

<Shot phone src="ntfy-battery.webp" alt="ntfy asks to turn off battery optimisation" caption="Tap “Fix now”." />

## 3. Choose the server (optional)

Skip this to use the public `ntfy.sh`. For [your own](#your-own-ntfy-server): the
three dots, **Settings, Default server**, enter its address, **Save**. Do it before
the next step.

<Shot phone src="ntfy-settings.webp" alt="The settings of ntfy" caption="“Default server” is under General." />
<Shot phone src="ntfy-server.webp" alt="Entering the address of the server" caption="The address of your own server." />

## 4. Turn it on in Mailmux

**Settings, Notifications, Notifications on this device**, allow them, and choose **ntfy**.
If they are on already, tap **Change** below the switch.

<Shot phone src="push-allow.webp" alt="Android asks whether Mailmux may send notifications" caption="Android asks once." />
<Shot phone src="push-on.webp" alt="Notifications are on" caption="The phone is now in the list of devices." />

## 5. Try it

Tap **Send test notification**. Within a few seconds a notice says *Notifications
are working*. From now on new mail shows up even while Mailmux is closed.

<Shot phone src="push-notice.webp" alt="Notifications with senders, first lines, a picture and buttons" caption="Tapping one opens that conversation." />

Each conversation has its own notification, stacked by account: the sender with their picture,
the subject and the first line. Opened out it has **Archive**, **Star** and **Mark as read**, and
the first attached picture. It goes away once you have read the mail somewhere else and open the
app, or at the next new mail.

If others can see your screen, turn off **Sender and subject in notifications** below the
switch. Then a notice only says how many new messages there are.

In ntfy you see an entry *com.lucacraft89.mailmux (UnifiedPush)*. Leave it
there: it is Mailmux's line.

## When not to be disturbed

- **Quiet hours**, below the switch: notices wait and come as one at the end.
- A [rule](../guide/organise#rules) can always notify, or never, for certain mail.

## Your own ntfy server

Next to Mailmux, as `docker-compose.yml` in a folder of its own:

```yaml
services:
  ntfy:
    image: binwiederhier/ntfy
    command: serve
    restart: unless-stopped
    environment:
      NTFY_BASE_URL: https://ntfy.example.org
      NTFY_CACHE_FILE: /var/cache/ntfy/cache.db
      NTFY_BEHIND_PROXY: "true"
    volumes: ["./cache:/var/cache/ntfy"]
    ports: ["127.0.0.1:2586:80"]
```

Put your [reverse proxy](../install/proxy) in front, with a name and a certificate
of its own. **Websockets on**, and a read timeout of some minutes. The address in
`NTFY_BASE_URL` must be exactly the one you enter in the app.

::: details With access control
If the server refuses anonymous visitors, UnifiedPush still needs to be let in:
senders write to random topics that begin with `up`.

```bash
docker compose exec ntfy ntfy access '*' 'up*' write-only
```

Then add your user in the ntfy app under **Settings, Manage users**, so that it may
read.
:::

Mailmux calls that address from the server, so it must reach it **with https**
and a certificate from a public authority.

## Other apps for UnifiedPush

Any distributor works: [NextPush](https://unifiedpush.org/users/distributors/nextpush/)
for Nextcloud, Conversations, and [others](https://unifiedpush.org/users/distributors/).
Mailmux asks which one. To change it later, tap **Change** below the switch.

## It does not work

| | |
| --- | --- |
| Mailmux does not offer ntfy | ntfy is missing or was never opened |
| *The push service did not answer* | ntfy cannot reach its server. Open ntfy and look for an error |
| *Test sent: 0 delivered, 1 failed* | The **Mailmux server** cannot reach the ntfy server, or its address is not https |
| *1 delivered*, but nothing shows | Battery optimisation: step 2. Opening ntfy brings the waiting notices |
| It worked, then stopped | Turn the switch in Mailmux off and on again, for instance after you changed the server in ntfy |
