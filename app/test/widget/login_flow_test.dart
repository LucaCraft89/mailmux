import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  testWidgets('server URL, password, then TOTP step, then inbox', (
    tester,
  ) async {
    final reqs = <http.Request>[];
    var loginCalls = 0;
    await pumpApp(
      tester,
      requests: reqs,
      handler: (req) {
        switch (req.url.path) {
          case '/api/v1/setup':
            return jsonResponse({'needs_setup': false});
          case '/api/v1/auth/login':
            loginCalls++;
            final body = jsonDecode(req.body) as Map<String, dynamic>;
            if (body['totp'] == null) {
              return jsonResponse({'error': 'totp_required'}, 400);
            }
            if (body['totp'] != '123456') {
              return jsonResponse({'error': 'unauthorized'}, 401);
            }
            return jsonResponse({
              'token': 'tok',
              'expires_at': '2027-01-01T00:00:00Z',
              'user': meJson(totp: true),
            });
          case '/api/v1/accounts':
            return jsonResponse([accountJson()]);
          case '/api/v1/threads':
            return jsonResponse([
              threadJson('t1', 'Welcome aboard', unread: 1),
            ]);
          case '/api/v1/oauth/google/status':
            return jsonResponse({'configured': false});
        }
        return jsonResponse({'error': 'not found'}, 404);
      },
    );

    // Native platforms start with the server field (no page origin).
    expect(find.byKey(const Key('login.server')), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('login.server')),
      'mail.example.com',
    );
    await tester.enterText(
      find.byKey(const Key('login.email')),
      'me@example.com',
    );
    await tester.enterText(
      find.byKey(const Key('login.password')),
      'a long password',
    );
    await tester.tap(find.byKey(const Key('login.submit')));
    await settle(tester);

    expect(reqs.first.url.toString(), 'https://mail.example.com/api/v1/setup');
    expect(find.byKey(const Key('login.totp')), findsOneWidget);
    expect(
      find.text(
        'Enter the 6-digit code from your authenticator app, or a recovery code',
      ),
      findsOneWidget,
    );

    await tester.enterText(find.byKey(const Key('login.totp')), '000000');
    await tester.tap(find.byKey(const Key('login.submit')));
    await settle(tester);
    expect(find.byKey(const Key('login.error')), findsOneWidget);
    expect(find.text('Wrong code. Try again.'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('login.totp')), '123456');
    await tester.tap(find.byKey(const Key('login.submit')));
    await settle(tester);

    expect(loginCalls, 3);
    expect(find.byType(HomeShell), findsOneWidget);
    expect(textContaining('Welcome aboard'), findsWidgets);
    final threadReq = reqs.lastWhere((r) => r.url.path == '/api/v1/threads');
    expect(threadReq.headers['Authorization'], 'Bearer tok');
    expect(threadReq.url.queryParameters['role'], 'inbox');
  });

  testWidgets('first run shows setup when needs_setup', (tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com'},
      handler: (req) => req.url.path == '/api/v1/setup'
          ? jsonResponse({'needs_setup': true})
          : jsonResponse({'error': 'not found'}, 404),
    );
    expect(find.text('Set up Mailmux'), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('setup.email')),
      'admin@example.com',
    );
    await tester.enterText(find.byKey(const Key('setup.password')), 'short');
    await tester.tap(find.byKey(const Key('setup.submit')));
    await settle(tester);
    expect(find.text('At least 12 characters'), findsWidgets);
  });
}
