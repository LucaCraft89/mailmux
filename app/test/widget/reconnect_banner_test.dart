import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher_platform_interface/link.dart';
import 'package:url_launcher_platform_interface/url_launcher_platform_interface.dart';

import '../helpers/fakes.dart';

class _Launcher extends UrlLauncherPlatform {
  final launched = <String>[];
  @override
  LinkDelegate? get linkDelegate => null;
  @override
  Future<bool> canLaunch(String url) async => true;
  @override
  Future<bool> launchUrl(String url, LaunchOptions options) async {
    launched.add(url);
    return true;
  }
}

void main() {
  late List<Map<String, dynamic>> starts;
  late String status;
  setUp(() {
    starts = [];
    status = 'needs_reauth';
  });

  http.Response route(http.Request req) {
    switch (req.url.path) {
      case '/api/v1/setup':
        return jsonResponse({'needs_setup': false});
      case '/api/v1/auth/me':
        return jsonResponse(meJson());
      case '/api/v1/accounts':
        return jsonResponse([
          {
            ...accountJson(),
            'provider': 'gmail',
            'email': 'me@gmail.com',
            'status': status,
          },
        ]);
      case '/api/v1/threads':
      case '/api/v1/mailboxes':
        return jsonResponse([]);
      case '/api/v1/oauth/google/start':
        starts.add(jsonDecode(req.body) as Map<String, dynamic>);
        return jsonResponse({'auth_url': 'https://accounts.example/auth'});
    }
    return jsonResponse({'error': 'not found'}, 404);
  }

  final stored = {
    'server_url': 'https://mail.example.com',
    'session_token': 't',
  };

  testWidgets('a broken Gmail account gets a banner that reconnects it', (
    tester,
  ) async {
    final launcher = _Launcher();
    UrlLauncherPlatform.instance = launcher;
    await pumpApp(tester, stored: stored, handler: route);
    expect(find.byKey(const Key('banner.reauth')), findsOneWidget);
    expect(textContaining('me@gmail.com'), findsWidgets);

    await tester.tap(find.byKey(const Key('banner.reauth.fix')));
    await settle(tester);
    expect(starts.single['login_hint'], 'me@gmail.com');
    expect(launcher.launched.single, 'https://accounts.example/auth');
  });

  testWidgets('Later hides the banner; healthy accounts never show it', (
    tester,
  ) async {
    await pumpApp(tester, stored: stored, handler: route);
    await tester.tap(find.byKey(const Key('banner.reauth.later')));
    await settle(tester);
    expect(find.byKey(const Key('banner.reauth')), findsNothing);
  });

  testWidgets('no banner when every account is active', (tester) async {
    status = 'active';
    await pumpApp(tester, stored: stored, handler: route);
    expect(find.byKey(const Key('banner.reauth')), findsNothing);
  });
}
