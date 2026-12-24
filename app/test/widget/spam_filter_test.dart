import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:mailmux/features/accounts/accounts_screen.dart';
import 'package:mailmux/features/shell/home_shell.dart';
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late bool on;
  late String role;
  late int spam;
  late String provider;
  Object? sent;

  Map<String, dynamic> status() => {
    'spam': spam,
    'other': 80,
    'spam_needed': 20,
    'other_needed': 50,
    'ready': spam >= 20,
  };

  http.Response route(http.Request req) => switch (req.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([
      {...accountJson(), 'provider': provider, 'spam_filter': on},
    ]),
    '/api/v1/mailboxes' => jsonResponse([
      {
        'id': 'mb1',
        'account_id': accountId,
        'remote_id': 'Junk',
        'name': 'Junk',
        'role': role,
        'selectable': true,
      },
    ]),
    '/api/v1/threads' => jsonResponse([]),
    '/api/v1/spam-filter' => jsonResponse(status()),
    '/api/v1/accounts/$accountId/spam-filter' => () {
      sent = jsonDecode(req.body);
      on = (sent! as Map)['enabled'] as bool;
      return jsonResponse(status());
    }(),
    _ => jsonResponse({'error': 'not found'}, 404),
  };

  setUp(() {
    on = false;
    role = 'spam';
    spam = 12;
    provider = 'imap';
    sent = null;
  });

  Future<void> open(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
    );
    Navigator.of(tester.element(find.byType(HomeShell)))
        .push(MaterialPageRoute<void>(builder: (_) => const AccountsScreen()));
    await settle(tester);
  }

  final tile = find.byKey(const Key('account.$accountId.spamFilter'));

  testWidgets('switching it on shows how far it has learned', (tester) async {
    await open(tester);
    await tester.tap(tile);
    await settle(tester);
    expect(sent, {'enabled': true});
    expect(find.textContaining('12 of 20 spam messages'), findsOneWidget);
  });

  testWidgets('POP3 accounts have it too', (tester) async {
    provider = 'pop3';
    await open(tester);
    expect(tile, findsOneWidget);
  });

  testWidgets('it says when it is working', (tester) async {
    on = true;
    spam = 30;
    await open(tester);
    expect(
      find.text('On. Learned from 30 spam messages and 80 others'),
      findsOneWidget,
    );
  });

  testWidgets('no switch without a Spam folder', (tester) async {
    role = 'custom';
    await open(tester);
    expect(tile, findsNothing);
  });
}
