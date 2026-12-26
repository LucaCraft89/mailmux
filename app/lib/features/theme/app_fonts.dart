import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'theme_controller.dart';
import 'theme_settings.dart';

/// Google Sans Flex and Google Sans Code. They come with the app, but are
/// only read once chosen: the web app would download them for everyone.
class GoogleSans {
  const GoogleSans._(this._text, this._code);

  static const family = 'GoogleSansFlex';
  static const codeFamily = 'GoogleSansCode';

  final String _text;
  final String _code;

  /// Style for what a mail sets no font for. The sandbox a mail is in loads
  /// nothing, so the fonts are part of it.
  String mailStyle(String html) =>
      '$_text${_usesCode.hasMatch(html) ? _code : ''}';

  static final _usesCode = RegExp(
    r'<(pre|code|kbd|samp|tt)\b',
    caseSensitive: false,
  );

  static const _dir = 'assets/fonts';

  static Future<GoogleSans> _load() async {
    Future<void> family(String name, List<String> weights) {
      final loader = FontLoader(name);
      for (final w in weights) {
        loader.addFont(rootBundle.load('$_dir/$name-$w.ttf'));
      }
      return loader.load();
    }

    Future<String> face(String name, String file, [String? range]) async {
      final b = await rootBundle.load('$_dir/mail/$file.woff2');
      final data = base64Encode(Uint8List.sublistView(b));
      return "@font-face{font-family:'$name';font-weight:300 800;"
          "src:url(data:font/woff2;base64,$data) format('woff2')"
          '${range == null ? '' : ';unicode-range:$range'}}';
    }

    final (_, _, latin, more, code) = await (
      family(GoogleSans.family, const ['Regular', 'Medium', 'Bold']),
      family(codeFamily, const ['Regular', 'Bold']),
      face('Mailmux Sans', 'flex-latin'),
      face('Mailmux Sans', 'flex-latin-ext', 'U+100-130,U+132-151,U+154-2BA'),
      face('Mailmux Code', 'code-latin'),
    ).wait;
    return GoogleSans._(
      '$latin$more'
          "html,body{font-family:'Mailmux Sans',system-ui,sans-serif}",
      '$code'
          "pre,code,kbd,samp,tt{font-family:'Mailmux Code',monospace}",
    );
  }
}

Future<GoogleSans>? _loading;

/// The Google fonts when they are chosen and ready, else null.
final googleSansProvider = FutureProvider<GoogleSans?>((ref) async {
  final on = ref.watch(
    themeSettingsProvider.select((t) => t.appFont == AppFont.googleSans),
  );
  return on ? await (_loading ??= GoogleSans._load()) : null;
});

/// The fonts' licences, for the list of licences.
void registerFontLicenses() => LicenseRegistry.addLicense(() async* {
  for (final (name, file) in const [
    ('Inter', 'Inter'),
    ('Google Sans Flex', 'GoogleSansFlex'),
    ('Google Sans Code', 'GoogleSansCode'),
  ]) {
    yield LicenseEntryWithLineBreaks([
      name,
    ], await rootBundle.loadString('assets/fonts/LICENSE-$file.txt'));
  }
});
