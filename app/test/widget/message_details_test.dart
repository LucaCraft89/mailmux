import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  final row = {
    'id': 'm0',
    'account_id': accountId,
    'thread_id': 't0',
    'subject': 'Dinner',
    'from_addr': 'ann@example.org',
    'from_name': 'Ann',
    'to_addrs': ['me@example.com', 'bob@example.net'],
    'cc_addrs': ['eve@example.net'],
    'is_seen': true,
    'mailboxes': ['inbox:INBOX'],
  };

  Future<void> openDetails(
    WidgetTester tester, {
    required Size size,
    Map<String, dynamic>? details,
  }) async {
    http.Response route(http.Request req) => switch (req.url.path) {
      '/api/v1/setup' => jsonResponse({'needs_setup': false}),
      '/api/v1/auth/me' => jsonResponse(meJson()),
      '/api/v1/accounts' => jsonResponse([accountJson()]),
      '/api/v1/mailboxes' => jsonResponse([]),
      '/api/v1/threads' => jsonResponse([threadJson('t0', 'Dinner')]),
      '/api/v1/threads/t0' => jsonResponse([row]),
      '/api/v1/messages/m0' => jsonResponse({
        ...row,
        'text': 'At eight',
        'attachments': <Object>[],
        'details': ?details,
      }),
      _ => jsonResponse({'error': 'not found'}, 404),
    };
    await pumpApp(
      tester,
      size: size,
      handler: route,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
    await tester.tap(find.text('Dinner').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('details.m0')));
    await settle(tester);
    expect(find.byKey(const Key('details')), findsOneWidget);
  }

  testWidgets('everybody in a message, to copy', (tester) async {
    String? clip;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          clip = (call.arguments as Map)['text'] as String;
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    await openDetails(
      tester,
      size: const Size(1400, 1000),
      details: {
        'from': {'name': 'Ann', 'address': 'ann@example.org'},
        'reply_to': [
          {'name': null, 'address': 'office@example.org'},
        ],
        'to': [
          {'name': 'Me', 'address': 'me@example.com'},
          {'name': 'Bob', 'address': 'bob@example.net'},
        ],
        'cc': [
          {'name': null, 'address': 'eve@example.net'},
        ],
        'bcc': <Object>[],
        'mailed_by': 'send.example.org',
        'signed_by': 'example.org',
        'tls': true,
      },
    );
    for (final s in ['Reply to', 'Cc', 'send.example.org', 'Signed by']) {
      expect(find.text(s), findsWidgets, reason: s);
    }
    expect(find.text('Bcc'), findsNothing);
    expect(find.byIcon(Icons.lock_outline), findsOneWidget);

    await tester.tap(find.byKey(const Key('details.copy.bob@example.net')));
    await settle(tester);
    expect(clip, 'bob@example.net');
    await tester.tap(find.byKey(const Key('details.copyAll.To')));
    await settle(tester);
    expect(clip, 'me@example.com, bob@example.net');
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('a phone, and a server that sends no details', (tester) async {
    await openDetails(tester, size: const Size(400, 850));
    expect(find.byType(BottomSheet), findsOneWidget);
    expect(
      find.byKey(const Key('details.copy.eve@example.net')),
      findsOneWidget,
    );
    expect(find.text('Mailed by'), findsNothing);
    expect(tester.takeException(), isNull);
  });
}
