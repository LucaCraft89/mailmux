{{flutter_js}}
{{flutter_build_config}}

// Load the app without Flutter's (deprecated) service worker, which would
// replace Mailmux's own, push_sw.js, at the same scope.
_flutter.loader.load();

if (window.isSecureContext && 'serviceWorker' in navigator) {
  const first = !navigator.serviceWorker.controller;
  navigator.serviceWorker.register('push_sw.js').then(
    async () => {
      if (!first) return;
      const worker = (await navigator.serviceWorker.ready).active;
      const tell = () =>
        worker.postMessage({
          type: 'loaded',
          urls: [document.baseURI, ...performance.getEntriesByType('resource').map((e) => e.name)],
        });
      // Files still on their way at the first call are done by the second.
      tell();
      setTimeout(tell, 15000);
    },
    () => {} // Blocked by the browser: the app only needs the server then.
  );
}
