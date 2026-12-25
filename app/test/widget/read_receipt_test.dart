import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late List<http.Request> requests;
  late Map<String, dynamic> extra;

  Future<void> open(WidgetTester tester) async {
    requests = [];
    final row = {
      'id': 'm0',
      'account_id': accountId,
      'thread_id': 't0',
      'subject': 'Dinner',
      'from_addr': 'ann@example.org',
      'from_name': 'Ann',
      'to_addrs': ['me@example.com'],
      'is_seen': true,
      'mailboxes': ['inbox:INBOX'],
    };
    http.Response route(http.Request req) {
      if (req.url.path == '/api/v1/messages/m0/receipt') {
        extra = {};
        return jsonResponse({'ok': true});
      }
      if (req.url.path == '/api/v1/send') return jsonResponse({'ok': true});
      return switch (req.url.path) {
        '/api/v1/setup' => jsonResponse({'needs_setup': false}),
        '/api/v1/auth/me' => jsonResponse(meJson()),
        '/api/v1/accounts' => jsonResponse([accountJson()]),
        '/api/v1/mailboxes' => jsonResponse([]),
        '/api/v1/threads' => jsonResponse([threadJson('t0', 'Dinner')]),
        '/api/v1/threads/t0' => jsonResponse([row]),
        '/api/v1/messages/m0' => jsonResponse({
          ...row,
          'text': 'At eight',
          'attachments': [],
          ...extra,
        }),
        _ => jsonResponse({'error': 'not found'}, 404),
      };
    }

    await pumpApp(
      tester,
      size: const Size(1400, 1400),
      handler: route,
      requests: requests,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
    );
  }

  Future<void> openMail(WidgetTester tester) async {
    await open(tester);
    await tester.tap(find.text('Dinner').first);
    await settle(tester);
  }

  Map<String, dynamic> answer() => jsonDecode(
    requests.singleWhere((r) => r.url.path.endsWith('/receipt')).body,
  ) as Map<String, dynamic>;

  testWidgets('a receipt goes out only when the user says so', (tester) async {
    extra = {'receipt_to': 'ann@example.org'};
    await openMail(tester);
    expect(textContaining('ann@example.org would like'), findsWidgets);
    expect(requests.where((r) => r.url.path.endsWith('/receipt')), isEmpty);
    await tester.tap(find.byKey(const Key('receipt.send.m0')));
    await settle(tester);
    expect(answer(), containsPair('send', true));
    expect(answer(), containsPair('subject', 'Read: Dinner'));
    expect(find.byKey(const Key('receipt.m0')), findsNothing);
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('or never', (tester) async {
    extra = {'receipt_to': 'ann@example.org'};
    await openMail(tester);
    await tester.tap(find.byKey(const Key('receipt.no.m0')));
    await settle(tester);
    expect(answer(), containsPair('send', false));
    expect(find.byKey(const Key('receipt.m0')), findsNothing);
  });

  testWidgets('shows who read it', (tester) async {
    extra = {
      'read_by': [
        {'reader': 'bob@example.org', 'read_at': '2026-12-18T10:00:00Z'},
      ],
    };
    await openMail(tester);
    expect(textContaining('Read by bob@example.org'), findsWidgets);
    expect(find.byKey(const Key('receipt.m0')), findsNothing);
  });

  testWidgets('the composer asks for one', (tester) async {
    extra = {};
    await open(tester);
    await tester.tap(find.text('Compose').first);
    await settle(tester);
    await tester.tap(find.byKey(const Key('compose.receipt')));
    await settle(tester, 100);
    expect(find.text('Asks for a read receipt'), findsOneWidget);
    final saved = requests.lastWhere((r) => r.url.path.contains('/drafts'));
    expect(jsonDecode(saved.body), containsPair('ask_receipt', true));
  });
}
