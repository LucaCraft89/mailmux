{{flutter_js}}
{{flutter_build_config}}

// Browsers offer the clipboard on https and localhost only. Over plain http
// the older way to copy still works, so that the copy buttons do something.
{
  const own = navigator.clipboard;
  const older = (text) => {
    let done = false;
    const fill = (e) => {
      e.clipboardData.setData('text/plain', text);
      e.preventDefault();
      e.stopImmediatePropagation();
      done = true;
    };
    document.addEventListener('copy', fill, true);
    try {
      document.execCommand('copy');
    } finally {
      document.removeEventListener('copy', fill, true);
    }
    if (!done) throw new Error('The browser does not allow copying.');
  };
  if (own) {
    const writeText = own.writeText.bind(own);
    own.writeText = (text) => writeText(text).catch(() => older(text));
  } else {
    const readText = async () => {
      throw new Error('The browser does not allow pasting.');
    };
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: async (text) => older(text), readText },
    });
  }
}

// Load the app without Flutter's (deprecated) service worker, which would
// replace Mailmux's own, push_sw.js, at the same scope.
_flutter.loader.load({
  // Emoji and other scripts: from this server (tool/web_fonts.sh), not Google.
  config: { fontFallbackBaseUrl: new URL('assets/noto/', document.baseURI).href },
});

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
