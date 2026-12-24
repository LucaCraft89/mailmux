import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/theme/own_files.dart';
import 'package:mailmux/features/theme/theme_screen.dart';
import 'package:mailmux/features/theme/theme_settings.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

/// White.
final _png = base64Decode(
  'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP8//8/'
  'AwMDEwMDAwMDAwAkBgMB/DXemwAAAABJRU5ErkJggg==',
);

void main() {
  test('text over a picture stays readable', () {
    final image = MemoryImage(_png);
    for (final (dark, light) in [
      (Colors.black, Colors.white),
      (Colors.black, Colors.black),
      (Colors.white, Colors.white),
      (const Color(0xFF808080), const Color(0xFF909090)),
    ]) {
      final b = Backdrop(image, dark, light);
      for (final brightness in Brightness.values) {
        for (final p in AppPalette.values) {
          final cs = buildScheme(ThemeSettings(palette: p), brightness);
          for (final over in [cs.surface, cs.surfaceContainer]) {
            final a = b.cover(cs, over, AppBackdrop.strong.cover);
            expect(a, inInclusiveRange(AppBackdrop.strong.cover, 1));
            for (final px in [dark, light]) {
              final behind = Color.alphaBlend(over.withValues(alpha: a), px);
              for (final text in [cs.onSurfaceVariant, cs.primary]) {
                final plain = contrastOf(text, over);
                expect(
                  contrastOf(text, behind),
                  greaterThanOrEqualTo((plain * 0.95).clamp(0, 4.5) - 0.01),
                );
              }
            }
          }
        }
      }
    }
  });

  testWidgets('a chosen picture is kept, shown and removed again', (
    tester,
  ) async {
    final calls = <String>[];
    final patches = <Object?>[];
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
          if (r.method == 'PATCH') patches.add(jsonDecode(r.body));
          return jsonResponse({'revision': 0, 'doc': <String, Object>{}});
        case '/theme/background':
          expect(r.bodyBytes, _png);
          return jsonResponse({'hash': 'h1'});
        case '/theme/background/h1' when r.method == 'GET':
          return http.Response.bytes(_png, 200);
        default:
          return jsonResponse(<Object>[]);
      }
    }

    await pumpApp(
      tester,
      handler: handler,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      overrides: [
        themeFilePickerProvider.overrideWithValue(
          ({required font}) async => ('p.png', Uint8List.fromList(_png)),
        ),
      ],
    );
    final backdrop = find.byKey(const Key('backdrop'));
    expect(backdrop, findsNothing);

    final navigator = tester.state<NavigatorState>(find.byType(Navigator));
    navigator.push(
      MaterialPageRoute<void>(builder: (_) => const ThemeScreen()),
    );
    await settle(tester);
    final choose = find.byKey(const Key('theme.background.choose'));
    await tester.ensureVisible(choose);
    // Pictures are decoded outside the test's own clock.
    await tester.runAsync(() async {
      await tester.tap(choose);
      for (var i = 0; i < 10; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 20));
        await tester.pump();
      }
    });
    await settle(tester);
    expect(calls, ['PUT /theme/background', 'GET /theme/background/h1']);
    expect(jsonEncode(patches.last), contains('"background":"h1"'));
    expect(find.byKey(const Key('theme.backdrop')), findsOneWidget);
    await tester.runAsync(() async {
      navigator.pop();
      for (var i = 0; i < 10; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 20));
        await tester.pump();
      }
    });
    await settle(tester);
    expect(backdrop, findsOneWidget);

    navigator.push(
      MaterialPageRoute<void>(builder: (_) => const ThemeScreen()),
    );
    await settle(tester);
    final remove = find.byKey(const Key('theme.background.remove'));
    await tester.ensureVisible(remove);
    await tester.tap(remove);
    await settle(tester);
    expect(calls.last, 'DELETE /theme/background/h1');
    navigator.pop();
    await settle(tester);
    expect(backdrop, findsNothing);
  });
}
