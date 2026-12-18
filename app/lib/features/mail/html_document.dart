import 'dart:math';

/// Wraps server-sanitised mail HTML in a document with a restrictive CSP, as
/// defence in depth on top of the sandbox: no scripts, no remote loads, no
/// forms; only inline styles and data: images.
String buildSandboxedDocument(String html) {
  const csp =
      "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; "
      "form-action 'none'; frame-src 'none'; base-uri 'none'";
  return '<!DOCTYPE html><html><head><meta charset="utf-8">'
      '<meta http-equiv="Content-Security-Policy" content="$csp">'
      '<meta name="viewport" content="width=device-width, initial-scale=1">'
      '<meta name="referrer" content="no-referrer">'
      // Links open in a new tab (web) or the system browser (native).
      '<base target="_blank">'
      '<style>html,body{margin:0;padding:8px;background:#fff;color:#202124;'
      'font-family:system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;font-size:14px;'
      'overflow-wrap:anywhere}img{max-width:100%;height:auto}table{max-width:100%}</style>'
      '</head><body>$html</body></html>';
}

/// Scripts are off, so the frame cannot report its content height. Estimate
/// one from the text length; the frame scrolls internally beyond it.
double estimateHtmlHeight(String html, String text, double width) {
  final charsPerLine = max(20, (width / 7.5).floor());
  final lines = text
      .split('\n')
      .fold<int>(0, (n, l) => n + 1 + l.length ~/ charsPerLine);
  final images = RegExp('<img', caseSensitive: false).allMatches(html).length;
  final tables = RegExp('<table', caseSensitive: false).allMatches(html).length;
  return (lines * 20.0 + images * 120 + tables * 40 + 48).clamp(160.0, 1400.0);
}
