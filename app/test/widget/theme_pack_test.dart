import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/theme/theme_pack.dart';
import 'package:mailmux/features/theme/theme_screen.dart';
import 'package:mailmux/features/theme/theme_settings.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

final _png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP8//8/'
  'AwMDEwMDAwMDAwAkBgMB/DXemwAAAABJRU5ErkJggg==',
);

void main() {
  test('a theme file holds the look, the picture and the font', () {
    final pack = ThemePack(
      code: const ThemeSettings(palette: AppPalette.vivid).code,
      backdrop: AppBackdrop.strong,
      background: _png,
      font: ('Mine.ttf', Uint8List.fromList([1, 2, 3])),
    );
    final back = ThemePack.decode(pack.encode())!;
    expect(back.code, pack.code);
    expect(back.backdrop, AppBackdrop.strong);
    expect(back.background, _png);
    expect(back.font!.$1, 'Mine.ttf');
    expect(back.font!.$2, [1, 2, 3]);
    final plain = ThemePack.decode(ThemePack(code: pack.code).encode())!;
    expect((plain.background, plain.font), (null, null));
  });

  test('other files are refused', () {
    final code = const ThemeSettings().code;
    for (final bad in [
      '',
      '[]',
      '{}',
      '{"mailmux_theme":1,"code":"red"}',
      '{"mailmux_theme":2,"code":"$code"}',
      '{"mailmux_theme":1,"code":"$code","background":"%%"}',
      '{"mailmux_theme":1,"code":"$code","background":5}',
      '{"mailmux_theme":1,"code":"$code","font":{"name":"x"}}',
    ]) {
      expect(ThemePack.decode(utf8.encode(bad)), null, reason: bad);
    }
    expect(ThemePack.decode(_png), null);
  });

  testWidgets('saves the theme in use and opens another', (tester) async {
    final calls = <String>[];
    Object? sent;
    var known = true;
    http.Response handler(http.Request r) {
      final path = r.url.path.replaceFirst('/api/v1', '');
      if (path.startsWith('/theme/')) calls.add('${r.method} $path');
      switch (path) {
        case '/setup':
          return jsonResponse({'needs_setup': false});
        case '/auth/me':
          return jsonResponse(meJson());
        case '/accounts':
          return jsonResponse([accountJson()]);
        case '/prefs':
          if (r.method == 'PATCH') sent = jsonDecode(r.body);
          return jsonResponse({'revision': 0, 'doc': <String, Object>{}});
        case '/theme/background':
          return known
              ? jsonResponse({'hash': 'h2'})
              : jsonResponse({'error': 'a picture is needed'}, 400);
        case '/theme/background/h2':
          return http.Response.bytes(_png, 200);
        default:
          return jsonResponse(<Object>[]);
      }
    }

    Uint8List? saved;
    Uint8List? file = ThemePack(
      code: 'mailmux-theme #00897b vivid round',
      backdrop: AppBackdrop.strong,
      background: _png,
    ).encode();
    await pumpApp(
      tester,
      handler: handler,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      overrides: [
        themePackPickerProvider.overrideWithValue(() async => file),
        themePackSaverProvider.overrideWithValue((name, bytes) async {
          saved = bytes;
          return null;
        }),
      ],
    );
    tester
        .state<NavigatorState>(find.byType(Navigator))
        .push(MaterialPageRoute<void>(builder: (_) => const ThemeScreen()));
    await settle(tester);
    Future<void> tap(String key) async {
      final f = find.byKey(Key(key));
      await tester.scrollUntilVisible(
        f,
        300,
        scrollable: find
            .descendant(
              of: find.byType(ThemeScreen),
              matching: find.byType(Scrollable),
            )
            .first,
      );
      await tester.ensureVisible(f);
      await settle(tester);
      // Pictures are decoded outside the test's own clock.
      await tester.runAsync(() async {
        await tester.tap(f);
        for (var i = 0; i < 10; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 20));
          await tester.pump();
        }
      });
      await settle(tester);
    }

    await tap('theme.open');
    expect(calls.first, 'PUT /theme/background');
    final look = jsonEncode(sent);
    expect(look, contains('"background":"h2"'));
    expect(look, contains('"seed_color":"#00897b"'));
    expect(look, contains('"corners":"round"'));
    expect(look, contains('"backdrop":"strong"'));

    await tap('theme.save');
    final pack = ThemePack.decode(saved!)!;
    expect(pack.code, 'mailmux-theme #00897b vivid round');
    expect(pack.background, _png);

    // A picture the server refuses changes nothing.
    sent = null;
    known = false;
    await tap('theme.open');
    file = utf8.encode('{}');
    await tap('theme.open');
    expect(find.text('This is not a Mailmux theme'), findsWidgets);
    expect(sent, null);
  });
}
