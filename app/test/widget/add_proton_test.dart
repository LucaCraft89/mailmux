import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/add_account_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final pin = 'ab' * 32;

  testWidgets('Proton: Bridge as the container serves it', (tester) async {
    final posts = <Map<String, dynamic>>[];
    http.Response route(http.Request req) {
      switch (req.url.path) {
        case '/api/v1/setup':
          return jsonResponse({'needs_setup': false});
        case '/api/v1/auth/me':
          return jsonResponse(meJson());
        case '/api/v1/accounts':
          if (req.method == 'POST') {
            posts.add(jsonDecode(req.body) as Map<String, dynamic>);
            if (posts.length == 1) {
              return jsonResponse({
                'error': 'untrusted_certificate:imap:$pin',
              }, 409);
            }
          }
          return jsonResponse(
            req.method == 'POST' ? accountJson() : [accountJson()],
          );
        case '/api/v1/threads':
        case '/api/v1/mailboxes':
          return jsonResponse([]);
      }
      return jsonResponse({'error': 'not found'}, 404);
    }

    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(1000, 1800),
    );
    Navigator.of(
      tester.element(find.byType(HomeShell)),
    ).push(MaterialPageRoute<void>(builder: (_) => const AddAccountScreen()));
    await settle(tester);

    await tester.tap(find.text('Proton Mail (Bridge)'));
    await settle(tester);
    expect(find.byKey(const Key('add.proton')), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('add.email')),
      'me@proton.example',
    );
    await tester.enterText(find.byKey(const Key('add.password')), 'from info');
    await tester.tap(find.byKey(const Key('add.submit')));
    await settle(tester);
    // Asked once: both services have the same certificate.
    await tester.tap(find.text('Trust this certificate'));
    await settle(tester);
    expect(posts, hasLength(2));
    expect(posts.last['provider'], 'imap');
    expect(posts.last['config'], {
      'host': 'bridge',
      'port': 2143,
      'security': 'starttls',
      'username': 'me@proton.example',
      'auth': {'method': 'password', 'password': 'from info'},
      'pinned_fingerprint': pin,
      'smtp': {
        'host': 'bridge',
        'port': 2025,
        'security': 'starttls',
        'pinned_fingerprint': pin,
      },
      'exclude_folders': ['All Mail', 'Starred'],
      'smtp_saves_sent': true,
    });
  });
}
