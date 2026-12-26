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

/// [html] with a look of its own, made dark: white becomes [background],
/// dark text light, and other colours keep their hue. All backgrounds end up
/// darker than all texts, so it does not matter which stands on which.
String inDarkColors(
  String html, {
  required Color background,
  required Color text,
}) {
  final maps = <String, Color Function(Color)>{
    'background': (c) => _darkBackground(c, background, text),
    'border': (c) => _darkBorder(c, background, text),
    'color': (c) => _lightText(c, background, text),
  };
  String recolor(String v, String what) => v.replaceAllMapped(_colorToken, (m) {
    final c = _parse(m[0]!.toLowerCase());
    return c == null ? m[0]! : cssColorWithAlpha(maps[what]!(c), c.a);
  });
  String css(String s) => s.replaceAllMapped(_declaration, (m) {
    final name = m[2]!.toLowerCase();
    final what = name.startsWith('background')
        ? 'background'
        : name == 'color'
        ? 'color'
        : 'border';
    return '${m[1]}${m[2]}${m[3]}${recolor(m[4]!, what)}';
  });

  return html
      .replaceAllMapped(
        RegExp(r'(<style[^>]*>)(.*?)(</style>)', dotAll: true),
        (m) => '${m[1]}${css(m[2]!)}${m[3]}',
      )
      .replaceAllMapped(RegExp(r'<[a-z][^>]*>'), (m) {
        final tag = m[0]!;
        if (!RegExp('color|background|border').hasMatch(tag)) return tag;
        return tag.replaceAllMapped(
          RegExp(r' (style|bgcolor|bordercolor|color)="([^"]*)"'),
          (a) {
            final v = a[2]!;
            final out = switch (a[1]) {
              'style' => css(v),
              'bgcolor' => recolor(v, 'background'),
              'bordercolor' => recolor(v, 'border'),
              _ => recolor(v, 'color'),
            };
            return ' ${a[1]}="$out"';
          },
        );
      });
}

/// How light the lightest background may be, and the darkest text.
const _maxBackground = 0.32;
const _minText = 0.68;

bool _grey(HSLColor c) =>
    c.saturation < 0.12 || c.lightness > 0.97 || c.lightness < 0.03;

Color _darkBackground(Color c, Color background, Color text) {
  final hsl = HSLColor.fromColor(c.withValues(alpha: 1));
  if (hsl.lightness <= _maxBackground) return c;
  if (_grey(hsl)) {
    return Color.lerp(background, text, (1 - hsl.lightness) * 0.4)!;
  }
  final base = HSLColor.fromColor(background).lightness;
  final l = base + (1 - hsl.lightness) * 0.5;
  return hsl.withLightness(l.clamp(0.0, _maxBackground)).toColor();
}

Color _darkBorder(Color c, Color background, Color text) {
  final hsl = HSLColor.fromColor(c.withValues(alpha: 1));
  if (_grey(hsl)) {
    return Color.lerp(background, text, 0.1 + (1 - hsl.lightness) * 0.4)!;
  }
  return hsl.withLightness(hsl.lightness.clamp(0.25, 0.5)).toColor();
}

Color _lightText(Color c, Color background, Color text) {
  final hsl = HSLColor.fromColor(c.withValues(alpha: 1));
  if (hsl.lightness >= _minText) return c;
  if (_grey(hsl)) return Color.lerp(text, background, hsl.lightness * 0.5)!;
  // Blue needs to be lighter than yellow to be read as well.
  var l = _minText;
  var out = hsl.withLightness(l).toColor();
  while (_contrast(out, background) < 6 && l < 0.9) {
    out = hsl.withLightness(l += 0.02).toColor();
  }
  return out;
}

final _declaration = RegExp(
  r'(^|[;{\s])(background(?:-color|-image)?|border(?:-[a-z]+)*|outline|color)'
  r'(\s*:\s*)([^;}]*)',
  caseSensitive: false,
);

/// A colour in a value; what an address holds is none.
final _colorToken = RegExp(
  r'url\([^)]*\)?|#[0-9a-f]{3,8}\b|(?:rgb|hsl)a?\([^)]*\)'
  r'|(?<![\w#-])[a-z]{3,20}(?![\w(-])',
  caseSensitive: false,
);

/// [c] at the opacity [a].
String cssColorWithAlpha(Color c, double a) => a >= 1
    ? cssColor(c)
    : '${cssColor(c)}${(a * 255).round().toRadixString(16).padLeft(2, '0')}';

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
  final h = RegExp(
    r'^hsla?\(\s*([\d.]+)(?:deg)?[\s,]+([\d.]+)%[\s,]+([\d.]+)%(?:[\s,/]+([\d.]+)(%?))?\s*\)$',
  ).firstMatch(s);
  if (h != null) {
    double at(int i) => double.tryParse(h[i] ?? '') ?? 0;
    final alpha = h[4] == null ? 1.0 : at(4) / (h[5] == '%' ? 100 : 1);
    return HSLColor.fromAHSL(
      alpha.clamp(0, 1),
      at(1) % 360,
      (at(2) / 100).clamp(0, 1),
      (at(3) / 100).clamp(0, 1),
    ).toColor();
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
  'aliceblue': 0xf0f8ff,
  'antiquewhite': 0xfaebd7,
  'azure': 0xf0ffff,
  'beige': 0xf5f5dc,
  'cornsilk': 0xfff8dc,
  'floralwhite': 0xfffaf0,
  'gainsboro': 0xdcdcdc,
  'ghostwhite': 0xf8f8ff,
  'honeydew': 0xf0fff0,
  'ivory': 0xfffff0,
  'khaki': 0xf0e68c,
  'lavender': 0xe6e6fa,
  'lemonchiffon': 0xfffacd,
  'lightblue': 0xadd8e6,
  'lightcyan': 0xe0ffff,
  'lightgreen': 0x90ee90,
  'lightyellow': 0xffffe0,
  'linen': 0xfaf0e6,
  'mintcream': 0xf5fffa,
  'mistyrose': 0xffe4e1,
  'oldlace': 0xfdf5e6,
  'seashell': 0xfff5ee,
  'skyblue': 0x87ceeb,
  'tomato': 0xff6347,
  'coral': 0xff7f50,
  'wheat': 0xf5deb3,
};
