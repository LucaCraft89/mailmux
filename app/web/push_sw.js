// Mailmux service worker: push notifications, and starting the app without
// the server.
//
// Registered by flutter_bootstrap.js. It is served same-origin from the web
// build root because the server's CSP allows scripts from 'self' only.
//
// It keeps the app's own files only, and uses them only when the server does
// not answer. Mail is kept by the app itself (lib/core/offline), never here.
//
// Payloads are content-free wake-ups (docs/dev/api.md, "Push"):
//   {"type":"new_mail","count":N}, {"type":"snooze_ended","count":N},
//   {"type":"no_answer","count":N},
//   {"type":"account_needs_reauth"}, {"type":"approval_needed"},
//   {"type":"digest_ready"}, {"type":"not_sent"},
//   {"type":"disk_space","full":bool}, {"type":"new_login"}, {"type":"test"}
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
    case 'no_answer': {
      const n = Number.isFinite(data.count) && data.count >= 1 ? Math.floor(data.count) : 1;
      return {
        body: n === 1 ? 'A message has had no answer' : n + ' messages have had no answer',
        tag: 'mailmux-no-answer',
        renotify: true,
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
    case 'new_login':
      return {
        body: 'New sign-in to your Mailmux account',
        tag: 'mailmux-login',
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

const APP_CACHE = 'mailmux-app';
const PATIENCE_MS = 5000;

// What the file is kept as, or null for anything that is not the app's.
function appFile(url, isPage) {
  const u = new URL(url);
  const scope = new URL(self.registration.scope);
  if (u.origin !== scope.origin || !u.pathname.startsWith(scope.pathname)) return null;
  const path = u.pathname.slice(scope.pathname.length);
  if (path === '' || path === 'index.html') return scope.href;
  if (isPage) return null;
  if (/^(assets|canvaskit|icons)\//.test(path) || /^[\w.-]+\.(js|mjs|wasm|json|png)$/.test(path)) {
    return scope.origin + u.pathname;
  }
  return null;
}

async function keep(key, response) {
  if (response.status !== 200 || response.redirected) return;
  const cache = await caches.open(APP_CACHE);
  await cache.put(key, response);
}

async function fromServerOrKept(event, key) {
  const kept = async () => (await caches.open(APP_CACHE)).match(key);
  const fetched = fetch(event.request).then((r) => {
    event.waitUntil(keep(key, r.clone()).catch(() => {}));
    return r;
  });
  const late = new Promise((done) => setTimeout(done, PATIENCE_MS)).then(kept);
  try {
    const r = await Promise.race([fetched, late]);
    if (r && r.status < 500) return r;
    return (await kept()) || (await fetched);
  } catch (e) {
    const k = await kept();
    if (k) return k;
    throw e;
  }
}

self.addEventListener('fetch', (event) => {
  if (event.request.method !== 'GET') return;
  const key = appFile(event.request.url, event.request.mode === 'navigate');
  if (key) event.respondWith(fromServerOrKept(event, key));
});

// The first visit loads the app before this worker runs: the page then says
// what it loaded.
self.addEventListener('message', (event) => {
  const urls = event.data && event.data.type === 'loaded' ? event.data.urls : null;
  if (!Array.isArray(urls)) return;
  event.waitUntil(
    (async () => {
      const cache = await caches.open(APP_CACHE);
      for (const url of urls) {
        const key = appFile(url, false);
        if (!key || (await cache.match(key))) continue;
        try {
          await keep(key, await fetch(url));
        } catch (_) {
          // Kept on the next visit.
        }
      }
    })()
  );
});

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
