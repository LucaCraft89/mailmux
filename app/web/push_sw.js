// Mailmux push service worker.
//
// Registered by the app (lib/core/push/device_push_web.dart) only when the
// user turns on "Notifications on this device". It is served same-origin
// from the web build root because the server's CSP allows scripts from 'self'
// only. It has no fetch handler: it never caches or intercepts requests.
//
// Payloads are content-free wake-ups (docs/API.md, "Push"):
//   {"type":"new_mail","count":N}, {"type":"snooze_ended","count":N},
//   {"type":"account_needs_reauth"}, {"type":"approval_needed"},
//   {"type":"digest_ready"}, {"type":"not_sent"},
//   {"type":"disk_space","full":bool}, {"type":"test"}
//
// A service worker cannot use the app's Dart localisations, so these strings
// are English only. Keep them in sync with PushStrings.english in
// lib/core/push/push_messages.dart.

'use strict';

const NEW_MAIL_TAG = 'mailmux-new-mail';

function noticeFor(data) {
  switch (data && data.type) {
    case 'new_mail': {
      const n = Number.isFinite(data.count) && data.count >= 1 ? Math.floor(data.count) : 1;
      return {
        body: n === 1 ? '1 new message' : n + ' new messages',
        tag: NEW_MAIL_TAG,
        renotify: true,
      };
    }
    case 'snooze_ended': {
      const n = Number.isFinite(data.count) && data.count >= 1 ? Math.floor(data.count) : 1;
      return {
        body: n === 1 ? 'A snoozed conversation is back' : n + ' snoozed conversations are back',
        tag: 'mailmux-snooze',
      };
    }
    case 'account_needs_reauth':
      return { body: 'An account needs to be reconnected', tag: 'mailmux-reauth' };
    case 'approval_needed':
      return {
        body: 'An assistant asks for your approval',
        tag: 'mailmux-approval',
        renotify: true,
      };
    case 'digest_ready':
      return { body: 'Your mail digest is ready', tag: 'mailmux-digest' };
    case 'not_sent':
      return { body: 'A message was not sent', tag: 'mailmux-not-sent', renotify: true };
    case 'disk_space':
      return {
        body: data.full === true
          ? "The server's disk is full: no new mail"
          : "The server's disk is filling up",
        tag: 'mailmux-disk',
        renotify: true,
      };
    case 'test':
      return { body: 'Notifications are working', tag: 'mailmux-test' };
    default:
      return null;
  }
}

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

self.addEventListener('push', (event) => {
  let data = null;
  try {
    data = event.data ? event.data.json() : null;
  } catch (_) {
    data = null;
  }
  // userVisibleOnly: every push must show something.
  const notice = noticeFor(data) || { body: 'New activity', tag: 'mailmux-other' };
  event.waitUntil(
    self.registration.showNotification('Mailmux', {
      body: notice.body,
      tag: notice.tag,
      renotify: !!notice.renotify,
      icon: 'icons/Icon-192.png',
      badge: 'icons/Icon-192.png',
      data: { url: self.registration.scope },
    })
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const target = (event.notification.data && event.notification.data.url) || '/';
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((list) => {
      for (const client of list) {
        if ('focus' in client) return client.focus();
      }
      return self.clients.openWindow ? self.clients.openWindow(target) : undefined;
    })
  );
});
