import 'package:flutter/painting.dart';

/// [html] to be shown in the app's own colours: [text] on [background]. Null
/// for mail with a look of its own (coloured backgrounds, many pictures),
/// which is better left as it was made.
///
/// Black text and white backgrounds, which most mail programs write out, go.
/// Other text colours stay, lighter or darker where they would be hard to
/// read. [html] is what the server cleaned: no `<` in attributes.
String? inThemeColors(
  String html, {
  required Color background,
  required Color text,
}) {
  if ('<img'.allMatches(html).length > 2) return null;
  var own = false;

  String css(String s) => s
      .replaceAllMapped(_backgroundCss, (m) {
        final v = m[2]!.trim();
        if (!_plainBackground(v)) own = true;
        return '${m[1]}background:none';
      })
      .replaceAllMapped(
        _colorCss,
        (m) => '${m[1]}color:${_readable(m[2]!, background, text)}',
      );

  final out = html
      .replaceAllMapped(
        RegExp(r'(<style[^>]*>)(.*?)(</style>)', dotAll: true),
        (m) => '${m[1]}${css(m[2]!)}${m[3]}',
      )
      .replaceAllMapped(RegExp(r'<[a-z][^>]*>'), (m) {
        final tag = m[0]!;
        if (!tag.contains('color') && !tag.contains('background')) return tag;
        return tag.replaceAllMapped(
          RegExp(r' (style|bgcolor|background|color)="([^"]*)"'),
          (a) {
            final v = a[2]!;
            switch (a[1]) {
              case 'style':
                return ' style="${css(v)}"';
              case 'color':
                return ' color="${_attribute(_readable(v, background, text), text)}"';
              case 'bgcolor' when _plainBackground(v):
                return '';
              default:
                own = true;
                return a[0]!;
            }
          },
        );
      });
  return own ? null : out;
}

final _backgroundCss = RegExp(
  r'(^|[;{\s])background(?:-color)?\s*:\s*([^;}]*)',
  caseSensitive: false,
);
final _colorCss = RegExp(
  r'(^|[;{\s])color\s*:\s*([^;}]*)',
  caseSensitive: false,
);

bool _plainBackground(String v) {
  final s = v.toLowerCase().replaceAll('!important', '').trim();
  if (s.isEmpty ||
      RegExp(r'^(none|transparent|inherit|initial|unset|window)\b')
          .hasMatch(s)) {
    return true;
  }
  final c = _parse(s) ?? _parse(s.split(' ').first);
  return c != null && (c.a == 0 || c.computeLuminance() > 0.93);
}

/// A CSS colour that can be read on [background].
String _readable(String v, Color background, Color text) {
  final s = v.toLowerCase().replaceAll('!important', '').trim();
  final c = _parse(s);
  if (c == null) return 'inherit';
  final hsl = HSLColor.fromColor(c);
  // Black, or nearly: the usual text.
  if (hsl.lightness < 0.2 && (hsl.saturation < 0.3 || hsl.lightness < 0.05)) {
    return 'inherit';
  }
  final dark = background.computeLuminance() < 0.5;
  var l = hsl.lightness;
  var out = c;
  while (_contrast(out, background) < 4.5 && l > 0 && l < 1) {
    l = (l + (dark ? 0.05 : -0.05)).clamp(0.0, 1.0);
    out = hsl.withLightness(l).toColor();
  }
  return cssColor(out);
}

String _attribute(String css, Color text) =>
    css == 'inherit' ? cssColor(text) : css;

double _contrast(Color a, Color b) {
  final x = a.computeLuminance(), y = b.computeLuminance();
  return x > y ? (x + 0.05) / (y + 0.05) : (y + 0.05) / (x + 0.05);
}

String cssColor(Color c) =>
    '#${(c.toARGB32() & 0xffffff).toRadixString(16).padLeft(6, '0')}';

Color? _parse(String s) {
  if (s.startsWith('#')) {
    var h = s.substring(1);
    if (h.length == 3 || h.length == 4) {
      h = [for (final x in h.split('')) '$x$x'].join();
    }
    final v = int.tryParse(h, radix: 16);
    if (v == null) return null;
    if (h.length == 6) return Color(0xff000000 | v);
    if (h.length == 8) return Color((v & 0xff) << 24 | v >> 8);
    return null;
  }
  final f = RegExp(r'^rgba?\(([^)]*)\)$').firstMatch(s);
  if (f != null) {
    final n = f[1]!
        .split(RegExp(r'[\s,/]+'))
        .where((x) => x.isNotEmpty)
        .map((x) => double.tryParse(x.replaceAll('%', '')))
        .toList();
    if (n.length < 3 || n.contains(null) || f[1]!.contains('%')) return null;
    int byte(double x) => x.clamp(0, 255).round();
    return Color.fromRGBO(
      byte(n[0]!),
      byte(n[1]!),
      byte(n[2]!),
      n.length > 3 ? n[3]!.clamp(0, 1).toDouble() : 1,
    );
  }
  final named = _names[s];
  return named == null ? null : Color(0xff000000 | named);
}

const _names = {
  'black': 0x000000,
  'windowtext': 0x000000,
  'white': 0xffffff,
  'whitesmoke': 0xf5f5f5,
  'snow': 0xfffafa,
  'silver': 0xc0c0c0,
  'gray': 0x808080,
  'grey': 0x808080,
  'dimgray': 0x696969,
  'dimgrey': 0x696969,
  'darkgray': 0xa9a9a9,
  'darkgrey': 0xa9a9a9,
  'lightgray': 0xd3d3d3,
  'lightgrey': 0xd3d3d3,
  'red': 0xff0000,
  'darkred': 0x8b0000,
  'maroon': 0x800000,
  'crimson': 0xdc143c,
  'orange': 0xffa500,
  'darkorange': 0xff8c00,
  'yellow': 0xffff00,
  'gold': 0xffd700,
  'green': 0x008000,
  'darkgreen': 0x006400,
  'lime': 0x00ff00,
  'olive': 0x808000,
  'teal': 0x008080,
  'aqua': 0x00ffff,
  'cyan': 0x00ffff,
  'blue': 0x0000ff,
  'darkblue': 0x00008b,
  'navy': 0x000080,
  'royalblue': 0x4169e1,
  'steelblue': 0x4682b4,
  'purple': 0x800080,
  'indigo': 0x4b0082,
  'magenta': 0xff00ff,
  'fuchsia': 0xff00ff,
  'pink': 0xffc0cb,
  'brown': 0xa52a2a,
};
