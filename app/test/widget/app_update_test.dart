import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:mailmux/core/sse/sse_client.dart';
import 'package:mailmux/core/util/app_version.dart';
import 'package:mailmux/features/settings/app_update.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher_platform_interface/link.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';

import '../helpers/fakes.dart';

class _Browser extends UrlLauncherPlatform {
  final opened = <String>[];
  @override
  LinkDelegate? get linkDelegate => null;
  @override
  Future<bool> launchUrl(String url, LaunchOptions options) async {
    opened.add(url);
    return true;
  }
}

void main() {
  test('which version is newer', () {
    const order = [
      '0.1.0-beta.2',
      '0.1.0-beta.10',
      '0.1.0-rc.1',
      '0.1.0',
      '0.1.1-beta.1',
      '0.2.0',
      '1.0.0',
    ];
    for (var i = 0; i < order.length; i++) {
      for (var j = 0; j < order.length; j++) {
        expect(isNewerVersion(order[i], order[j]), i > j);
      }
    }
    expect(isNewerVersion('0.1.0', 'development'), isFalse);
    expect(isNewerVersion('', '0.1.0'), isFalse);
  });

  const drawer = Key('drawer.appUpdate');

  Future<void> open(
    WidgetTester tester, {
    String? suffix = '-android-arm64-v8a.apk',
    String version = '0.1.0-beta.3',
    String host = 'https://files.example',
  }) async {
    final sse = SilentSse();
    await pumpApp(
      tester,
      sse: sse,
      stored: {
        'server_url': 'https://mail.example.com',
        'session_token': 'tok',
      },
      overrides: [
        appVersionProvider.overrideWithValue(version),
        appFileProvider.overrideWithValue(suffix),
      ],
      handler: (r) => switch (r.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/threads' => jsonResponse(<Object>[]),
        _ => jsonResponse({'error': 'not found'}, 404),
      },
    );
    expect(find.byKey(drawer), findsNothing);
    sse.controllers.last.add(
      SseMessage(
        jsonEncode({
          'type': 'apps',
          'version': '0.1.0-beta.4',
          'url': 'https://releases.example/4',
          'files': [
            for (final s in ['android-arm64-v8a.apk', 'windows-x64.zip'])
              {
                'name': 'mailmux-0.1.0-beta.4-$s',
                'url': '$host/mailmux-0.1.0-beta.4-$s',
              },
          ],
        }),
      ),
    );
    await tester.pumpAndSettle();
  }

  testWidgets('an old app offers the file for its device', (tester) async {
    final browser = _Browser();
    UrlLauncherPlatform.instance = browser;
    await open(tester);
    await tester.ensureVisible(find.byKey(drawer));
    await tester.tap(find.byKey(drawer));
    await tester.pumpAndSettle();
    expect(find.textContaining('0.1.0-beta.4'), findsOneWidget);
    expect(find.textContaining('version 0.1.0-beta.3'), findsOneWidget);
    await tester.tap(find.byKey(const Key('appUpdate.download')));
    await tester.pumpAndSettle();
    expect(browser.opened, [
      'https://files.example/mailmux-0.1.0-beta.4-android-arm64-v8a.apk',
    ]);
    expect(find.byKey(const Key('appUpdate')), findsNothing);
  });

  testWidgets('nothing to say in the browser', (tester) async {
    await open(tester, suffix: null);
    expect(find.byKey(drawer), findsNothing);
  });

  testWidgets('nor to a new app', (tester) async {
    await open(tester, version: '0.1.0-beta.4');
    expect(find.byKey(drawer), findsNothing);
  });

  testWidgets('nor without a file for it', (tester) async {
    await open(tester, suffix: '-linux-amd64.deb');
    expect(find.byKey(drawer), findsNothing);
  });

  testWidgets('nor with an address that is none of the web', (tester) async {
    await open(tester, host: 'intent://files.example');
    expect(find.byKey(drawer), findsNothing);
  });
}
