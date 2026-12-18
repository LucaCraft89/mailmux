import 'dart:js_interop';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

bool htmlViewSupported() => true;

/// A sandboxed iframe with no scripts, no same-origin, no forms and no top
/// navigation. Popups are allowed, and escape the sandbox, only so that links
/// (which the document targets at `_blank`) open as normal pages in a new tab.
Widget buildHtmlView(String document) {
  return HtmlElementView.fromTagName(
    key: ValueKey(document.hashCode),
    tagName: 'iframe',
    onElementCreated: (Object el) {
      final f = el as web.HTMLIFrameElement;
      f.setAttribute('sandbox', 'allow-popups allow-popups-to-escape-sandbox');
      f.setAttribute('referrerpolicy', 'no-referrer');
      f.setAttribute('loading', 'lazy');
      f.style.border = 'none';
      f.style.width = '100%';
      f.style.height = '100%';
      f.style.backgroundColor = '#ffffff';
      f.srcdoc = document.toJS;
    },
  );
}
