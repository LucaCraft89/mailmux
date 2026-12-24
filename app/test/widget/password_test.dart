import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  Map<String, String> loggedIn() => {
    'server_url': 'https://mail.example.com',
    'session_token': 'tok',
  };

  Future<List<http.Request>> open(
    WidgetTester tester, {
    required bool totp,
  }) async {
    final reqs = <http.Request>[];
    await pumpApp(
      tester,
      stored: loggedIn(),
      requests: reqs,
      size: const Size(1400, 2800),
      handler: (req) {
        switch (req.url.path) {
          case '/api/v1/setup':
            return jsonResponse({'needs_setup': false});
          case '/api/v1/auth/me':
            return jsonResponse(meJson(totp: totp, recoveryCodes: 10));
          case '/api/v1/auth/password':
            final b = jsonDecode(req.body) as Map<String, dynamic>;
            if (b['current_password'] != 'old password!!') {
              return jsonResponse({'error': 'wrong_password'}, 400);
            }
            return jsonResponse({'ok': true});
        }
        return jsonResponse([]);
      },
    );
    await tester.tap(find.text('Settings'));
    await settle(tester);
    await tester.tap(find.byKey(const Key('password.change')));
    await settle(tester);
    return reqs;
  }

  testWidgets('validates locally, maps wrong password, sends the code', (
    tester,
  ) async {
    final reqs = await open(tester, totp: true);
    await tester.enterText(find.byKey(const Key('password.current')), 'x');
    await tester.enterText(find.byKey(const Key('password.new')), 'short');
    await tester.enterText(find.byKey(const Key('password.confirm')), 'other');
    await tester.tap(find.byKey(const Key('password.submit')));
    await settle(tester);
    expect(find.text('At least 12 characters'), findsOneWidget);
    expect(find.text('Passwords do not match'), findsOneWidget);
    expect(reqs.where((r) => r.url.path == '/api/v1/auth/password'), isEmpty);

    await tester.enterText(
      find.byKey(const Key('password.new')),
      'a brand new password',
    );
    await tester.enterText(
      find.byKey(const Key('password.confirm')),
      'a brand new password',
    );
    await tester.enterText(find.byKey(const Key('password.code')), '123456');
    await tester.tap(find.byKey(const Key('password.submit')));
    await settle(tester);
    expect(find.text('Wrong password'), findsOneWidget);

    await tester.enterText(
      find.byKey(const Key('password.current')),
      'old password!!',
    );
    await tester.tap(find.byKey(const Key('password.submit')));
    await settle(tester);
    final sent = jsonDecode(
      reqs.lastWhere((r) => r.url.path == '/api/v1/auth/password').body,
    );
    expect(sent, {
      'current_password': 'old password!!',
      'new_password': 'a brand new password',
      'code': '123456',
    });
    expect(find.text('Password changed'), findsOneWidget);
  });

  testWidgets('no code field without two-factor login', (tester) async {
    await open(tester, totp: false);
    expect(find.byKey(const Key('password.code')), findsNothing);
  });
}
