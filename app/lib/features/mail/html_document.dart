import 'dart:math';

import 'package:flutter/painting.dart';

import 'mail_colors.dart';

/// Where on the page a part of match [n] is.
typedef MarkArea = ({int n, Rect area});

/// Wraps server-sanitised mail HTML in a document with a restrictive CSP, as
/// defence in depth on top of the sandbox: no scripts, no remote loads, no
/// forms; only inline styles and data: images.
/// With [colors] the mail stands on the app's own background instead of a
/// white sheet, [side] from the edges. With [fit], layouts made for a wide
/// screen give up their fixed widths on a narrow one; whoever draws it takes
/// the class `fit` off a message that is too wide even so, and shrinks it.
/// With [dim], pictures are a little darker, and those that may be see-through
/// get a light edge, as they were made for a white page. [fonts] is style for
/// what the mail sets no font for.
String buildSandboxedDocument(
  String html, {
  ({Color background, Color text, Color link})? colors,
  bool fit = true,
  double side = 0,
  bool dim = false,
  String fonts = '',
}) {
  final look = colors == null
      ? 'background:#fff;color:#202124;'
      : 'background:${cssColor(colors.background)};'
            'color:${cssColor(colors.text)};';
  final links = colors == null ? '' : 'a{color:${cssColor(colors.link)}}';
  final padding = colors == null ? '8px' : '0 ${side}px';
  // Pictures and columns made for 600 pixels and more.
  const narrow =
      '@media(max-width:599px){'
      '.fit :is(table,div,section,center,p){max-width:100vw!important;min-width:0!important}'
      '.fit :is(td,th){min-width:0!important}'
      '.fit img{max-width:100%!important}}';
  const dimmed =
      'img{filter:brightness(.88)}'
      'img[src^="data:image/png"],img[src^="data:image/gif"],img[src^="data:image/webp"]'
      '{filter:brightness(.92) drop-shadow(0 0 1px rgba(255,255,255,.55))}';
  const csp =
      "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; "
      "form-action 'none'; frame-src 'none'; base-uri 'none'";
  return '<!DOCTYPE html><html${fit ? ' class="fit" data-fit="1"' : ''}><head><meta charset="utf-8">'
      '<meta http-equiv="Content-Security-Policy" content="$csp">'
      '<meta name="viewport" content="width=device-width, initial-scale=1">'
      '<meta name="referrer" content="no-referrer">'
      // Links open in a new tab (web) or the system browser (native).
      '<base target="_blank">'
      '<style>html,body{margin:0;height:auto!important;$look'
      'font-family:system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;font-size:14px;'
      'overflow-wrap:anywhere}${links}img{max-width:100%;height:auto}table{max-width:100%}'
      'body{padding:$padding}${fit ? narrow : ''}${dim ? dimmed : ''}'
      'mark[data-f]{background:#ffe082!important;color:#202124!important}$fonts</style>'
      '</head><body>$html</body></html>';
}

/// A guess from the length of the text, until the view was measured.
double estimateHtmlHeight(String html, String text, double width) {
  final charsPerLine = max(20, (width / 7.5).floor());
  final lines = text
      .split('\n')
      .fold<int>(0, (n, l) => n + 1 + l.length ~/ charsPerLine);
  final images = RegExp('<img', caseSensitive: false).allMatches(html).length;
  final tables = RegExp('<table', caseSensitive: false).allMatches(html).length;
  return (lines * 20.0 + images * 240 + tables * 40 + 48).clamp(160.0, 1400.0);
}
