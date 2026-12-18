import 'dart:js_interop';

import 'package:flutter/widgets.dart';
import 'package:web/web.dart' as web;

bool htmlViewSupported() => true;

/// A fully sandboxed iframe: `sandbox=""` grants nothing (no scripts, no
/// same-origin, no forms, no popups, no top navigation).
Widget buildHtmlView(String document) {
  return HtmlElementView.fromTagName(
    key: ValueKey(document.hashCode),
    tagName: 'iframe',
    onElementCreated: (Object el) {
      final f = el as web.HTMLIFrameElement;
      f.setAttribute('sandbox', '');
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
