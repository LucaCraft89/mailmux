import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../helpers/fakes.dart';

void main() {
  late Map<String, dynamic>? trust;

  http.Response route(http.Request req) => switch (req.url.path) {
    '/api/v1/setup' => jsonResponse({'needs_setup': false}),
    '/api/v1/auth/me' => jsonResponse(meJson()),
    '/api/v1/accounts' => jsonResponse([accountJson()]),
    '/api/v1/mailboxes' => jsonResponse([]),
    '/api/v1/threads' => jsonResponse([
      {...threadJson('t0', 'Your parcel'), 'trust': ?trust?['level']},
    ]),
    '/api/v1/threads/t0' => jsonResponse([
      {
        'id': 'm0',
        'account_id': accountId,
        'thread_id': 't0',
        'subject': 'Your parcel',
        'from_addr': 'info@poste-it.example',
        'from_name': 'Poste',
        'to_addrs': ['me@example.com'],
        'is_seen': true,
        'mailboxes': ['INBOX'],
      },
    ]),
    '/api/v1/messages/m0' => jsonResponse({
      'id': 'm0',
      'account_id': accountId,
      'thread_id': 't0',
      'subject': 'Your parcel',
      'from_addr': 'info@poste-it.example',
      'text': 'Pay the customs fee',
      'attachments': [],
      'trust': ?trust,
    }),
    _ => jsonResponse({'error': 'not found'}, 404),
  };

  Future<void> open(WidgetTester tester) async {
    await pumpApp(
      tester,
      stored: {'server_url': 'https://mail.example.com', 'session_token': 't'},
      handler: route,
      size: const Size(1400, 900),
    );
    await tester.tap(find.text('Your parcel').first);
    await settle(tester);
  }

  testWidgets('a suspicious message says why, all reasons a tap away', (
    tester,
  ) async {
    trust = {
      'level': 'suspicious',
      'reasons': [
        {
          'code': 'link_text_mismatch',
          'detail': 'www.poste.it → 203.0.113.9',
          'weight': -2,
        },
        {'code': 'ip_link', 'detail': '203.0.113.9', 'weight': -2},
        {'code': 'first_time_sender', 'weight': -1},
      ],
    };
    await open(tester);
    // The row warns too.
    expect(find.byKey(const Key('thread.trust.t0')), findsOneWidget);
    expect(find.text('This message looks suspicious'), findsOneWidget);
    expect(
      textContaining('A link shows one site but opens another'),
      findsWidgets,
    );
    await tester.tap(find.text('Why?'));
    await settle(tester);
    expect(find.byKey(const Key('trust.sheet')), findsOneWidget);
    expect(textContaining('A link goes to a bare IP address'), findsWidgets);
    expect(find.text('First message from this sender.'), findsOneWidget);
  });

  testWidgets('trusted mail gets a small line with its reasons', (
    tester,
  ) async {
    trust = {
      'level': 'trusted',
      'reasons': [
        {'code': 'dmarc_pass', 'detail': 'poste.it', 'weight': 1},
        {'code': 'known_correspondent', 'weight': 1},
      ],
    };
    await open(tester);
    expect(find.text('Trusted sender'), findsOneWidget);
    await tester.tap(find.byKey(const Key('trust.m0')));
    await settle(tester);
    expect(
      find.text("The sender's domain poste.it is verified (DMARC)."),
      findsOneWidget,
    );
  });

  testWidgets('normal mail shows no badge', (tester) async {
    trust = {'level': 'normal', 'reasons': []};
    await open(tester);
    expect(find.byKey(const Key('trust.m0')), findsNothing);
    expect(find.byKey(const Key('thread.trust.t0')), findsNothing);
    expect(find.text('Trusted sender'), findsNothing);
  });

  testWidgets('a server without trust scores shows no badge', (tester) async {
    trust = null;
    await open(tester);
    expect(find.byKey(const Key('trust.m0')), findsNothing);
  });
}
